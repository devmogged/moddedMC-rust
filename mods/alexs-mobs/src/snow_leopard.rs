//! Snow leopard from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    equipment,
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:snow_leopard";
pub const TARGET: u64 = 63011;
pub const MELEE: u64 = 63012;
pub const FOOD: u64 = 63013;
const PREY: &str = "alexsmobs:snow_leopard_targets";
const BREED: &str = "alexsmobs:snow_leopard_breedables";
const FLOOR: &str = "alexsmobs:snow_leopard_spawns";
const WALK: f64 = 0.35_f32 as f64;
const SNEAK: f64 = 0.25;
const ATTRIBUTES: &[(&str, f64)] = &[
    ("minecraft:max_health", 30.),
    ("minecraft:attack_damage", 6.),
    ("minecraft:movement_speed", WALK),
    ("minecraft:follow_range", 64.),
    ("minecraft:step_height", 2.),
];
// Forge's snowy tag is represented by its vanilla snowy members plus the
// explicit biome alternatives from DefaultBiomes.SNOW_LEOPARD.
const BIOMES: &str = "minecraft:snowy_plains|minecraft:ice_spikes|minecraft:snowy_taiga|minecraft:snowy_beach|minecraft:frozen_river|minecraft:frozen_ocean|minecraft:deep_frozen_ocean|minecraft:grove|minecraft:snowy_slopes|minecraft:frozen_peaks|minecraft:jagged_peaks|terralith:frozen_cliffs|terralith:glacial_chasm|terralith:snowy_badlands|terralith:emerald_peaks|terralith:rocky_mountains|terralith:scarlet_mountains|terralith:snowy_shield|terralith:skylands_winter";

pub fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Attackable)?;
    mobs::require_presentation()?;
    mobs::require_loot()?.require_killer_looting_bonus()?;
    mob_ai::require()?.require_vanilla_avoid()?;
    effects::require()?.require_mob_sounds()?;
    stacks::require()?.require_pickup()?;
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
            attributes: ATTRIBUTES,
        },
    )?;
    mobs::require_loot()
        .map_err(missing)?
        .killer_looting_bonus(reg, KIND, 2)?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.2, 1.3, 1.3 * 0.85],
        false,
        "minecraft:powder_snow",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 18,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.add_vanilla_avoid(
        reg,
        &mob_ai::VanillaAvoid {
            kind: "minecraft:creeper",
            avoid_kind: KIND,
            priority: 3,
            target_selector: true,
            distance: 6.0,
            slow_speed: 1.0,
            fast_speed: 1.2,
        },
    )?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (MELEE, 3, goal_control::MOVE | goal_control::LOOK),
        (FOOD, 7, goal_control::MOVE),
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
    entities::require()
        .map_err(missing)?
        .on_damage_accepted(reg, KIND, super::hurt)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:snow_leopard_idle",
        "alexsmobs:snow_leopard_hurt",
        "alexsmobs:snow_leopard_hurt",
        "minecraft:entity.cat.step",
    )
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let p = check.position;
    let mut state = [0];
    world.read(&[Pos { y: p.y - 1, ..p }], &mut state)
        && c.describe_state(state[0])
            .is_some_and(|s| t.contains("block", FLOOR, s.split('[').next().unwrap_or(&s)))
        && world.raw_brightness(p, 0).is_some_and(|l| l > 8)
}

pub fn immune(damage: &str) -> bool {
    matches!(damage, "minecraft:fall" | "minecraft:freeze")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Rest {
    #[default]
    Awake,
    Sitting,
    Sleeping,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Hunt {
    #[default]
    Direct,
    Stalk,
    Leap,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    rest: Rest,
    rest_ticks: u16,
    hunt: Hunt,
    sneaking: bool,
    slowed: bool,
    vantage: Option<[f64; 3]>,
    jump_cooldown: u8,
    swipe: u8,
    left: bool,
    target: Option<(i32, [u8; 16])>,
    last_hit: i32,
    unseen: u8,
    food: Option<i32>,
    food_uuid: Option<[u8; 16]>,
    food_walk: u8,
}
impl Default for State {
    fn default() -> Self {
        Self {
            rest: Rest::Awake,
            rest_ticks: 0,
            hunt: Hunt::Direct,
            sneaking: false,
            slowed: false,
            vantage: None,
            jump_cooldown: 0,
            swipe: 0,
            left: false,
            target: None,
            last_hit: -1,
            unseen: 0,
            food: None,
            food_uuid: None,
            food_walk: 0,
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
    fn wake(&mut self) {
        self.rest = Rest::Awake;
        self.rest_ticks = 0;
    }
    fn update_sneak_speed(&mut self, sneaking: bool, set_speed: impl FnOnce(f64) -> bool) {
        if sneaking != self.slowed && set_speed(if sneaking { SNEAK } else { WALK }) {
            self.slowed = sneaking;
        }
    }
    fn begin_rest(&mut self, sitting: bool, roll: u16) {
        self.rest = if sitting {
            Rest::Sitting
        } else {
            Rest::Sleeping
        };
        self.rest_ticks = if sitting {
            200 + roll % 800
        } else {
            2000 + roll % 2600
        };
    }
    fn rest_tick(&mut self, interrupted: bool) {
        if self.rest != Rest::Awake {
            if interrupted || self.rest_ticks == 0 {
                self.wake();
            } else {
                self.rest_ticks -= 1;
            }
        }
    }
    fn begin_hunt(&mut self, distance: f64, retaliating_player: bool) {
        self.hunt = if distance > if retaliating_player { 10. } else { 4. } {
            Hunt::Stalk
        } else {
            Hunt::Direct
        };
        self.vantage = None;
        self.jump_cooldown = 0;
        self.sneaking = false;
    }
    fn reset_hunt(&mut self) {
        self.hunt = Hunt::Direct;
        self.vantage = None;
        self.jump_cooldown = 0;
        self.sneaking = false;
    }
    fn consume_hit(&mut self, hit: i32, age: i32) -> bool {
        if hit == self.last_hit || age.saturating_sub(hit) > 100 {
            return false;
        }
        self.last_hit = hit;
        true
    }
    fn accept_alert(&mut self, attacker: (i32, [u8; 16]), juvenile: bool) -> bool {
        if juvenile || self.target.is_some() {
            return false;
        }
        self.target = Some(attacker);
        self.unseen = 0;
        self.reset_hunt();
        self.wake();
        true
    }
    fn next_swipe(&mut self, close: bool, left: bool) -> u8 {
        if self.swipe == 0 {
            if close {
                self.swipe = 1;
                self.left = left;
            }
            return 0;
        }
        let frame = self.swipe;
        self.swipe = if frame == 13 { 0 } else { frame + 1 };
        frame
    }
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}
fn eyes(e: Entity<'_>) -> Option<[f64; 3]> {
    let mut p = e.view()?.position;
    p[1] += e.eye_height()?;
    Some(p)
}
fn visible(world: World<'_>, mob: Entity<'_>, other: Entity<'_>) -> bool {
    eyes(mob)
        .zip(eyes(other))
        .and_then(|(a, b)| world.raycast(a, b, Some(mob.id())))
        .is_some_and(|(block, _)| block.is_none())
}
fn valid(m: mobs::Mobs, mob: Entity<'_>, t: Entity<'_>) -> bool {
    mob.id() != t.id()
        && t.is_attackable() == Some(true)
        && t.flags() & entities::ENTITY_ALIVE != 0
        && !matches!(m.game_mode(t), Some(1 | 3))
        && !m.allied(mob, t)
}
fn baby(mob: Entity<'_>) -> bool {
    mobs::require_lifecycle()
        .ok()
        .and_then(|m| m.age(mob))
        .is_some_and(|age| age < 0)
}
// AnimalAIHurtByTargetNotBaby.java:17-29: a juvenile alerts idle adults
// of its own species, then stops its retaliation goal.
fn alert_adults(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(e), Ok(ai), Some(v), Some(age)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
        mob.age(),
    ) else {
        return;
    };
    let Some((id, hit)) = ai.last_hurt_by(mob) else {
        return;
    };
    if !s.consume_hit(hit, age) {
        return;
    }
    let Some(attacker) = e
        .with_entity(world, id, |t| {
            (valid(m, mob, t) && m.kind(t) != Some(KIND))
                .then(|| m.uuid(t).map(|u| (id, u)))
                .flatten()
        })
        .flatten()
    else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(64.);
    let (min, max) = mob
        .body()
        .map_or((v.position, v.position), |b| (b.min, b.max));
    for other in e.entities_matching(
        world,
        [min[0] - range, min[1] - 10., min[2] - range],
        [max[0] + range, max[1] + 10., max[2] + range],
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        e.with_entity(world, other, |adult| {
            if m.kind(adult) != Some(KIND)
                || adult.flags() & entities::ENTITY_ALIVE == 0
                || ai.target(adult).is_some()
                || !e
                    .with_entity(world, id, |t| valid(m, adult, t))
                    .unwrap_or(false)
            {
                return;
            }
            let mut state = State::load(adult);
            if state.accept_alert(attacker, baby(adult)) {
                state.save(adult);
                ai.set_target(world, adult, Some(id));
            }
        });
    }
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(e), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(64.);
    let mut selected = None;
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && mob.age().is_some_and(|age| s.consume_hit(hit, age))
    {
        selected = e
            .with_entity(world, id, |t| {
                (valid(m, mob, t) && m.kind(t) != Some(KIND))
                    .then(|| m.uuid(t).map(|u| (id, u)))
                    .flatten()
            })
            .flatten();
    }
    if selected.is_none()
        && let Some((id, uuid)) = s.target
    {
        let keep = e
            .with_entity(world, id, |t| {
                if !valid(m, mob, t)
                    || m.uuid(t) != Some(uuid)
                    || t.view()
                        .is_none_or(|tv| dist2(v.position, tv.position) > range * range)
                {
                    return false;
                }
                s.unseen = if visible(world, mob, t) {
                    0
                } else {
                    s.unseen.saturating_add(1)
                };
                s.unseen <= 60
            })
            .unwrap_or(false);
        if keep {
            return;
        }
    }
    if selected.is_none()
        && super::random(10) == 0
        && let Ok(tags) = tags::require()
    {
        let mut nearest = range * range;
        for id in e.entities_matching(
            world,
            v.position.map(|p| p - range),
            v.position.map(|p| p + range),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ) {
            if let Some(Some((d, uuid))) = e.with_entity(world, id, |t| {
                if !valid(m, mob, t)
                    || !tags.contains(
                        "entity_type",
                        PREY,
                        m.kind(t).unwrap_or_else(|| t.registry_id()),
                    )
                {
                    return None;
                }
                Some((dist2(v.position, t.view()?.position), m.uuid(t)?))
            }) && d < nearest
            {
                nearest = d;
                selected = Some((id, uuid));
            }
        }
    }
    if s.target != selected {
        s.reset_hunt();
        if let Some((id, _)) = selected {
            e.with_entity(world, id, |t| {
                if let Some(tv) = t.view() {
                    s.begin_hunt(
                        dist2(v.position, tv.position).sqrt(),
                        t.registry_id() == "minecraft:player"
                            && ai
                                .last_hurt_by(mob)
                                .is_some_and(|(attacker, _)| attacker == id),
                    );
                }
            });
        }
    }
    s.target = selected;
    s.unseen = 0;
    ai.set_target(world, mob, selected.map(|(id, _)| id));
}

fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]
}
fn stable(world: World<'_>, p: Pos) -> bool {
    world.block_solid(Pos { y: p.y - 1, ..p }) == Some(true)
        && world.block_solid(p) == Some(false)
        && world.block_solid(Pos { y: p.y + 1, ..p }) == Some(false)
        && world.fluid_id(p).as_deref() == Some("minecraft:empty")
}
fn vantage(
    world: World<'_>,
    ai: mob_ai::MobAi,
    mob: Entity<'_>,
    prey: Entity<'_>,
    from: [f64; 3],
    target: [f64; 3],
) -> Option<[f64; 3]> {
    const LIMIT: f64 = std::f32::consts::FRAC_PI_2 as f64;
    let base = (target[2] - from[2]).atan2(target[0] - from[0]) - LIMIT;
    let bounded = |bound| {
        prey.combat_random_int(bound)
            .unwrap_or_else(|| super::random(bound as u64) as i32)
    };
    let mut highest: Option<[f64; 3]> = None;
    for _ in 0..10 {
        let mut best_score = f32::NEG_INFINITY;
        let mut best = None;
        for _ in 0..10 {
            let angle_roll = prey
                .combat_random_float()
                .unwrap_or_else(|| super::random(1 << 24) as f32 / (1 << 24) as f32);
            let radius_roll = ((u64::from(bounded(1 << 26) as u32) << 27)
                | u64::from(bounded(1 << 27) as u32)) as f64
                / (1_u64 << 53) as f64;
            let angle = base + f64::from(2. * angle_roll - 1.) * LIMIT;
            let radius = radius_roll.sqrt() * f64::from(std::f32::consts::SQRT_2) * 8.;
            let (x, z) = (-radius * angle.sin(), radius * angle.cos());
            if x.abs() > 8. || z.abs() > 8. {
                continue;
            }
            let p = pos([
                target[0] + x.floor(),
                target[1] + f64::from(bounded(7) - 2),
                target[2] + z.floor(),
            ]);
            if p.y < 0 || !stable(world, p) {
                continue;
            }
            if let Some(score) = ai.navigation_score(mob, p)
                && score.malus == 0.
                && score.preference > best_score
            {
                best_score = score.preference;
                best = Some(center(p));
            }
        }
        if let Some(at) = best
            && dist2(at, target) > 50.
            && highest.is_none_or(|previous| at[1] > previous[1])
        {
            highest = Some(at);
        }
    }
    highest.or_else(|| {
        let reflected = std::array::from_fn(|axis| 2. * from[axis] - target[axis]);
        ai.sample_land_pos(mob, 10, 10, Some(reflected))
    })
}
fn leap_motion(from: [f64; 3], to: [f64; 3], old: [f64; 3]) -> [f64; 3] {
    let x = to[0] - from[0];
    let z = to[2] - from[2];
    let d = x * x + z * z;
    if d > 1e-7 {
        let n = d.sqrt();
        [
            x / n * 0.9 + old[0] * 0.8,
            0.6_f32 as f64 + old[1] * 0.8,
            z / n * 0.9 + old[2] * 0.8,
        ]
    } else {
        [x, 0.6_f32 as f64, z]
    }
}
fn swipe_reaches(distance: f64, attacker_width: f64, target_width: f64, sight: bool) -> bool {
    sight && distance < target_width + attacker_width + 0.6
}

fn attack(world: World<'_>, mob: Entity<'_>, t: Entity<'_>, s: &mut State) {
    let (Ok(ai), Some(v), Some(tv)) = (mob_ai::require(), mob.view(), t.view()) else {
        return;
    };
    let distance = dist2(v.position, tv.position).sqrt();
    let sight = visible(world, mob, t);
    let damage = mob.attribute_value("minecraft:attack_damage").unwrap_or(6.) as f32;
    s.jump_cooldown = s.jump_cooldown.saturating_sub(1);
    match s.hunt {
        Hunt::Stalk => {
            if s.vantage.is_none_or(|p| dist2(p, tv.position) > 250.) {
                s.vantage = vantage(world, ai, mob, t, v.position, tv.position);
            } else if let Some(p) = s.vantage {
                s.sneaking = true;
                ai.walk_to(mob, p, 1.);
                if dist2(v.position, p) < 9. && sight {
                    s.hunt = Hunt::Leap;
                    ai.stop(mob);
                }
            }
        }
        Hunt::Leap => {
            ai.look_at(mob, tv.position);
            mob.change(&EntityChange {
                mask: entities::SET_BODY_YAW,
                body_yaw: v.yaw,
                ..Default::default()
            });
            if distance < 3. && sight {
                ai.attack(world, mob, t.id(), damage * 2.5);
                s.reset_hunt();
            } else if v.on_ground && s.jump_cooldown == 0 {
                s.sneaking = false;
                s.jump_cooldown = 10 + super::random(10) as u8;
                mob.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: leap_motion(v.position, tv.position, v.motion),
                    ..Default::default()
                });
            }
        }
        Hunt::Direct => {
            s.sneaking = false;
            ai.walk_to(mob, tv.position, 1.);
            ai.look_at(mob, tv.position);
            let frame = s.next_swipe(distance < 3., super::random(2) == 0);
            if frame == 5 && distance < 3. {
                ai.attack(world, mob, t.id(), damage);
            }
            if frame == 7
                && swipe_reaches(
                    distance,
                    mob.body().map_or(1.2, |b| b.max[0] - b.min[0]),
                    t.body().map_or(0.6, |b| b.max[0] - b.min[0]),
                    sight,
                )
            {
                ai.attack(world, mob, t.id(), damage);
                let yaw = v.yaw + if s.left { 90. } else { -90. };
                let resist = t
                    .attribute_value("minecraft:knockback_resistance")
                    .unwrap_or(0.);
                t.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: super::pack3::kangaroo_knockback(
                        tv.motion,
                        yaw,
                        0.5,
                        resist,
                        tv.on_ground,
                    ),
                    ..Default::default()
                });
            }
        }
    }
}

pub(super) fn meat(id: &str) -> bool {
    // Modern food components do not retain the Java isMeat flag.
    matches!(
        id,
        "minecraft:beef"
            | "minecraft:cooked_beef"
            | "minecraft:porkchop"
            | "minecraft:cooked_porkchop"
            | "minecraft:chicken"
            | "minecraft:cooked_chicken"
            | "minecraft:mutton"
            | "minecraft:cooked_mutton"
            | "minecraft:rabbit"
            | "minecraft:cooked_rabbit"
            | "minecraft:rotten_flesh"
            | "alexsmobs:moose_ribs"
            | "alexsmobs:cooked_moose_ribs"
            | "alexsmobs:lobster_tail"
            | "alexsmobs:cooked_lobster_tail"
            | "alexsmobs:sopa_de_macaco"
            | "alexsmobs:blobfish"
            | "alexsmobs:boiled_emu_egg"
            | "alexsmobs:kangaroo_meat"
            | "alexsmobs:cooked_kangaroo_meat"
            | "alexsmobs:kangaroo_burger"
            | "alexsmobs:raw_catfish"
            | "alexsmobs:cooked_catfish"
            | "alexsmobs:flying_fish"
    )
}
fn food_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (at.map(|p| p - 8.5), at.map(|p| p + 9.5))
}

fn empty_main_hand(mob: Entity<'_>) -> bool {
    equipment::require().is_ok_and(|eq| {
        eq.living_held_item(mob, true)
            .is_none_or(|id| id == "minecraft:air")
    })
}

fn food_goal(phase: u32, world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let (Ok(st), Ok(e), Ok(ai), Ok(m), Some(v)) = (
        stacks::require(),
        entities::require(),
        mob_ai::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return false;
    };
    let eligible = |item: Entity<'_>| {
        item.age().is_some_and(|age| age > 30)
            && st
                .entity_stack(item)
                .and_then(|b| super::pack2_items::item(&b))
                .is_some_and(|id| meat(&id))
    };
    if phase == goal_phase::STOP {
        s.food = None;
        s.food_uuid = None;
        ai.stop(mob);
        return false;
    }
    if s.rest != Rest::Awake || s.target.is_some() || m.is_in_love(mob) == Some(true) {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if mob.vehicle().is_some() || !m.passengers(mob).is_empty() || !empty_main_hand(mob) {
            return false;
        }
        if super::random(10) != 0 && world.game_time().is_none_or(|t| t % 10 != 0) {
            return false;
        }
        let (min, max) = food_bounds(v.position);
        let nearest = e
            .entities_matching(
                world,
                min,
                max,
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                e.with_entity(world, id, |item| {
                    if !eligible(item) {
                        return None;
                    }
                    Some((id, m.uuid(item)?, dist2(v.position, item.view()?.position)))
                })
                .flatten()
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        s.food = nearest.map(|(id, _, _)| id);
        s.food_uuid = nearest.map(|(_, uuid, _)| uuid);
    }
    let (Some(id), Some(uuid)) = (s.food, s.food_uuid) else {
        return false;
    };
    e.with_entity(world, id, |item| {
        if m.uuid(item) != Some(uuid) || !eligible(item) {
            return false;
        }
        let Some(iv) = item.view() else { return false };
        if phase == goal_phase::CONTINUE && !ai.navigating(mob) {
            return false;
        }
        if matches!(phase, goal_phase::START | goal_phase::TICK) {
            if s.food_walk == 0 {
                ai.walk_to(mob, iv.position, 1.);
                s.food_walk = 30 + super::random(40) as u8;
            } else {
                s.food_walk -= 1;
            }
            if phase == goal_phase::TICK
                && dist2(v.position, iv.position) < 2.
                && empty_main_hand(mob)
                && let Some(b) = st.entity_stack(item)
                && st.take_one(item, &b).is_some()
            {
                m.heal(mob, 5.);
                s.food = None;
                s.food_uuid = None;
                ai.stop(mob);
            }
        }
        true
    })
    .unwrap_or(false)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let mut s = State::load(mob);
    let result = match key {
        TARGET => {
            if phase == goal_phase::TICK {
                if baby(mob) {
                    alert_adults(world, mob, &mut s);
                    s.target = None;
                    if let Ok(ai) = mob_ai::require() {
                        ai.set_target(world, mob, None);
                    }
                } else {
                    choose_target(world, mob, &mut s);
                }
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        MELEE => {
            if phase == goal_phase::STOP {
                if let Ok(ai) = mob_ai::require() {
                    ai.stop(mob);
                }
                s.reset_hunt();
                s.swipe = 0;
                false
            } else if !baby(mob)
                && s.rest == Rest::Awake
                && let Some((id, uuid)) = s.target
                && let (Ok(e), Ok(m)) = (entities::require(), mobs::require())
            {
                e.with_entity(world, id, |t| {
                    if !valid(m, mob, t) || m.uuid(t) != Some(uuid) {
                        return false;
                    }
                    if phase == goal_phase::START
                        && let (Some(v), Some(tv), Ok(ai)) =
                            (mob.view(), t.view(), mob_ai::require())
                    {
                        s.begin_hunt(
                            dist2(v.position, tv.position).sqrt(),
                            t.registry_id() == "minecraft:player"
                                && ai
                                    .last_hurt_by(mob)
                                    .is_some_and(|(attacker, _)| attacker == id),
                        );
                    } else if phase == goal_phase::TICK {
                        attack(world, mob, t, &mut s);
                    }
                    true
                })
                .unwrap_or(false)
            } else {
                false
            }
        }
        FOOD => food_goal(phase, world, mob, &mut s),
        _ => false,
    };
    s.save(mob);
    result
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let breed = click
        .stack
        .read()
        .and_then(|b| super::pack2_items::item(&b))
        .is_some_and(|id| super::pack2_items::tagged(BREED, &id));
    if !breed {
        return UseResult::Pass;
    }
    if m.feed_breeding(mob, player, &mut click.stack) {
        wake(mob);
        UseResult::Success
    } else {
        UseResult::Fail
    }
}
pub fn wake(mob: Entity<'_>) {
    let mut s = State::load(mob);
    s.wake();
    s.save(mob);
}

fn rest_interrupted(
    target: bool,
    water_contact: Option<(bool, bool, bool)>,
    in_bubble: bool,
    in_love: bool,
) -> bool {
    target || in_love || in_bubble || water_contact.is_some_and(|(water, _, _)| water)
}

fn in_bubble_column(world: World<'_>, position: [f64; 3]) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos(position)], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|id| id.split('[').next() == Some("minecraft:bubble_column"))
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1) {
        mob.set_step_height(2.);
        if let Ok(goals) = mob_ai::require_goal_control() {
            for (kind, priority, speed) in [
                (native::SWIM, 1, 1.),
                (native::FOLLOW_PARENT, 6, 1.1),
                (native::WANDER, 7, 1.),
            ] {
                goals.add(mob, kind, priority, speed, "");
            }
            goals.add(mob, native::LOOK_AT_ENTITY, 8, 15., "minecraft:player");
            goals.add(mob, native::LOOK_AROUND, 8, 1., "");
            if baby(mob) {
                goals.add(mob, native::ESCAPE_DANGER, 2, 1.25, "");
            }
        }
    }
    if !baby(mob)
        && mobs::require_lifecycle().ok().and_then(|l| l.age(mob)) == Some(0)
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        // Remove the baby-only panic once, on the growth transition.
        if mob.age() == Some(1) || mob.age().is_some_and(|a| a % 20 == 0) {
            goals.remove(mob, native::ESCAPE_DANGER, Some(2));
        }
    }
    let water_contact = mob.water_contact();
    let in_bubble =
        !water_contact.is_some_and(|(water, _, _)| water) && in_bubble_column(world, v.position);
    let interrupted = rest_interrupted(
        s.target.is_some(),
        water_contact,
        in_bubble,
        m.is_in_love(mob) == Some(true),
    );
    s.rest_tick(interrupted);
    if s.rest == Rest::Awake
        && !interrupted
        && s.swipe == 0
        && s.food.is_none()
        && dist2(v.motion, [0.; 3]) < 0.03
        && super::random(340) == 0
    {
        let sitting = super::random(2) != 0;
        s.begin_rest(
            sitting,
            super::random(if sitting { 800 } else { 2600 }) as u16,
        );
    }
    if s.rest != Rest::Awake {
        ai.stop(mob);
    }
    let sneaking = s.sneaking && s.target.is_some();
    if let Ok(h) = mobs::require_health() {
        s.update_sneak_speed(sneaking, |speed| {
            h.set_attribute(mob, "minecraft:movement_speed", speed)
        });
    }
    if let Ok(p) = mobs::require_presentation() {
        let pose = match (s.rest, s.hunt, s.swipe) {
            (Rest::Sitting, _, _) => "sitting",
            (Rest::Sleeping, _, _) => "sleeping",
            (_, Hunt::Leap, _) if !v.on_ground => "tackling",
            (_, _, _) if sneaking => "sneaking",
            (_, _, n) if n > 0 => {
                if s.left {
                    "attack_left"
                } else {
                    "attack_right"
                }
            }
            _ => "",
        };
        p.set(
            world,
            mob,
            pose,
            if s.rest == Rest::Sleeping {
                "sleeping"
            } else {
                ""
            },
        );
    }
    s.save(mob);
}

pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (State::load(mob).rest != Rest::Awake).then_some([0.; 3])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sneak_speed_changes_only_on_transitions_and_retries_failed_writes() {
        let mut s = State::default();
        let mut writes = Vec::new();
        s.update_sneak_speed(false, |_| panic!("idle must preserve the base speed"));
        s.update_sneak_speed(true, |speed| {
            assert_eq!(speed, SNEAK);
            false
        });
        for sneaking in [true, true, false, false] {
            s.update_sneak_speed(sneaking, |speed| {
                writes.push(speed);
                true
            });
        }
        assert_eq!(writes, [SNEAK, WALK]);
    }
    #[test]
    fn bubble_columns_prevent_and_interrupt_rest() {
        let mut s = State::default();
        s.begin_rest(false, 0);
        assert!(!rest_interrupted(
            false,
            Some((false, false, false)),
            false,
            false
        ));
        assert!(rest_interrupted(
            false,
            Some((true, false, false)),
            false,
            false
        ));
        // The third SDK contact bit is lava, not a bubble column.
        assert!(!rest_interrupted(
            false,
            Some((false, false, true)),
            false,
            false
        ));
        let interrupted = rest_interrupted(false, Some((false, false, false)), true, false);
        assert!(interrupted);
        s.rest_tick(interrupted);
        assert_eq!(s.rest, Rest::Awake);
    }

    #[test]
    fn juvenile_alert_is_consumed_once_and_only_idle_adults_accept() {
        // AnimalAIHurtByTargetNotBaby.java:17-29.
        let mut cub = State::default();
        let attacker = (42, [7; 16]);
        assert!(cub.consume_hit(10, 11));
        assert!(!cub.consume_hit(10, 12));
        assert!(!cub.consume_hit(11, 112));
        assert!(cub.consume_hit(112, 113));
        assert!(!cub.accept_alert(attacker, true));
        assert_eq!(cub.target, None);

        let mut adult = State::default();
        adult.begin_rest(false, 0);
        assert!(adult.accept_alert(attacker, false));
        assert_eq!(adult.target, Some(attacker));
        assert_eq!(adult.rest, Rest::Awake);
        assert!(!adult.accept_alert((43, [8; 16]), false));
        assert_eq!(adult.target, Some(attacker));
    }
    #[test]
    fn stalk_thresholds_and_leap_velocity() {
        let mut s = State::default();
        s.begin_hunt(4., false);
        assert_eq!(s.hunt, Hunt::Direct);
        s.begin_hunt(4.01, false);
        assert_eq!(s.hunt, Hunt::Stalk);
        s.begin_hunt(10., true);
        assert_eq!(s.hunt, Hunt::Direct);
        s.begin_hunt(10.01, true);
        assert_eq!(s.hunt, Hunt::Stalk);
        assert!(!s.sneaking);
        s.sneaking = true;
        s.hunt = Hunt::Leap;
        s.reset_hunt();
        assert_eq!(s.hunt, Hunt::Direct);
        assert!(!s.sneaking);
        let v = leap_motion([0.; 3], [3., 8., 4.], [0.1, 0.2, 0.3]);
        assert!(
            (v[0] - 0.62).abs() < 1e-6 && (v[1] - 0.76).abs() < 1e-6 && (v[2] - 0.96).abs() < 1e-6
        );
    }
    #[test]
    fn rest_bounds_and_interruptions() {
        let mut s = State::default();
        s.begin_rest(true, 799);
        assert_eq!(s.rest_ticks, 999);
        s.begin_rest(false, 2599);
        assert_eq!(s.rest_ticks, 4599);
        s.rest_tick(true);
        assert_eq!(s.rest, Rest::Awake);
        s.begin_rest(true, 0);
        for _ in 0..200 {
            s.rest_tick(false);
        }
        assert_eq!(s.rest, Rest::Sitting);
        s.rest_tick(false);
        assert_eq!(s.rest, Rest::Awake);
    }
    #[test]
    fn swipe_reach_tracks_both_current_body_widths() {
        assert!(!swipe_reaches(2.5, 1.2, 0.6, true));
        assert!(swipe_reaches(2.5, 2.4, 0.6, true));
        assert!(!swipe_reaches(2.0, 0.6, 0.6, true));
        assert!(swipe_reaches(2.0, 0.6, 1.2, true));
        assert!(!swipe_reaches(3.0, 1.2, 1.2, true));
        assert!(!swipe_reaches(1.0, 2.4, 0.6, false));
    }
    #[test]
    fn food_search_uses_offset_box_and_preserves_target_identity() {
        let (min, max) = food_bounds([10., 20., -30.]);
        assert_eq!(min, [1.5, 11.5, -38.5]);
        assert_eq!(max, [19.5, 29.5, -20.5]);
        let state = State {
            food: Some(42),
            food_uuid: Some([7; 16]),
            ..State::default()
        };
        let saved = serde_json::to_vec(&state).unwrap();
        assert_eq!(serde_json::from_slice::<State>(&saved).unwrap(), state);
    }

    #[test]
    fn swipe_frames_and_state_roundtrip() {
        let mut s = State::default();
        assert_eq!(s.next_swipe(true, true), 0);
        let frames: Vec<_> = (0..13).map(|_| s.next_swipe(false, false)).collect();
        assert_eq!(frames, (1..=13).collect::<Vec<_>>());
        assert_eq!(s.swipe, 0);
        s.begin_rest(false, 1700);
        s.begin_hunt(9., false);
        assert_eq!(
            serde_json::from_slice::<State>(&serde_json::to_vec(&s).unwrap()).unwrap(),
            s
        );
        assert!(meat("alexsmobs:moose_ribs"));
        assert!(!meat("minecraft:apple"));
    }
}
