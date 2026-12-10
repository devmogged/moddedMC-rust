//! Tiger from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::{self, EntitiesExtension, Entity, EntityChange},
    equipment,
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:tiger";
pub const TARGET: u64 = 63161;
pub const MELEE: u64 = 63162;
pub const FOOD: u64 = 63163;
const PREY: &str = "alexsmobs:tiger_targets";
const BREED: &str = "alexsmobs:tiger_breedables";
const BLESSING: &str = "alexsmobs:tigers_blessing";
const FEAR: &str = "alexsmobs:fear";
const WALK: f64 = 0.25;
const RUN: f64 = 0.4_f32 as f64;
const BIOMES: &str = "minecraft:bamboo_jungle|biomesoplenty:bamboo_grove|minecraft:cherry_grove|terralith:sakura_grove|terralith:sakura_valley|terralith:amethyst_canyon|terralith:amethyst_rainforest|terralith:skylands_spring|biomesoplenty:snowblossom_grove";
const ATTRIBUTES: &[(&str, f64)] = &[
    ("minecraft:max_health", 50.),
    ("minecraft:attack_damage", 12.),
    ("minecraft:movement_speed", WALK),
    ("minecraft:follow_range", 86.),
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Attackable)?;
    entities::require()?.require_extension(EntitiesExtension::GlobalLookup)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    mobs::require()?.require_extension(MobsExtension::OffspringInitialization)?;
    mobs::require_presentation()?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_custom_effects()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_effect_flags()?;
    effects::require()?.require_game_events()?;
    effects::require()?.require_entity_sound()?;
    stacks::require()?.require_pickup()?;
    equipment::require()?.require_living_hands()?;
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
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.45, 1.2, 1.02],
        false,
        "minecraft:bamboo",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 30,
            min_count: 1,
            max_count: 3,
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
        (TARGET, 2, goal_control::TARGET),
        (MELEE, 3, goal_control::MOVE | goal_control::LOOK),
        (FOOD, 1, goal_control::MOVE),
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
    m.on_bred(reg, KIND, bred)?;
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
        Some(super::pack5::lifecycle_travel),
    )?;
    let fx = effects::require().map_err(missing)?;
    fx.register_custom_effect(
        reg,
        BLESSING,
        EffectCategory::Beneficial,
        0xffd75e,
        &[],
        blessing,
    )?;
    fx.register_custom_effect(
        reg,
        FEAR,
        EffectCategory::Neutral,
        0x7474f7,
        &[EffectModifier {
            attribute: "minecraft:movement_speed",
            id: "alexsmobs:fear",
            amount: -1.,
            operation: EffectModifierOperation::AddMultipliedBase,
        }],
        fear,
    )?;
    fx.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:tiger_hurt",
        "alexsmobs:tiger_hurt",
        "minecraft:entity.cat.step",
    )
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world
        .raw_brightness(check.position, 0)
        .is_some_and(|l| l > 8)
        && world.fluid_id(check.position).as_deref() == Some("minecraft:empty")
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/tiger");
    }
}
fn blessing(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    true
}
fn fear(_: World<'_>, e: Entity<'_>, _: EffectInstance) -> bool {
    if let Some(v) = e.view()
        && v.motion[1] > 0.
        && !e.water_contact().is_some_and(|(water, _, _)| water)
    {
        e.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [v.motion[0], 0., v.motion[2]],
            ..Default::default()
        });
    }
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Rest {
    #[default]
    Awake,
    Sitting,
    Sleeping,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    PawLeft,
    PawRight,
    Leap,
    Tail,
}
impl Animation {
    fn length(self) -> u8 {
        match self {
            Self::None => 0,
            Self::PawLeft | Self::PawRight => 15,
            Self::Leap => 20,
            Self::Tail => 45,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    white: bool,
    rest: Rest,
    rest_ticks: u16,
    running: bool,
    stealth: bool,
    hold: Option<u8>,
    animation: Animation,
    frame: u8,
    cooldown: u8,
    target: Option<(i32, [u8; 16])>,
    target_origin: TargetOrigin,
    scared: Option<i32>,
    last_hit: i32,
    anger: u16,
    food: Option<i32>,
    food_walk: u8,
    ambient_time: i32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum TargetOrigin {
    #[default]
    Other,
    Player,
    Retaliation,
}
impl TargetOrigin {
    fn retained(self, distance_squared: f64, follow_range: f64, anger: u16) -> bool {
        let range = if self == Self::Player {
            4.
        } else {
            follow_range
        };
        distance_squared <= range * range && (self != Self::Retaliation || anger > 0)
    }
}
impl Default for State {
    fn default() -> Self {
        Self {
            white: false,
            rest: Rest::Awake,
            rest_ticks: 0,
            running: false,
            stealth: false,
            hold: None,
            animation: Animation::None,
            frame: 0,
            cooldown: 0,
            target: None,
            target_origin: TargetOrigin::Other,
            scared: None,
            last_hit: -1,
            anger: 0,
            food: None,
            food_walk: 0,
            ambient_time: 0,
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
    fn start_rest(&mut self, sitting: bool, roll: u16) {
        self.rest = if sitting {
            Rest::Sitting
        } else {
            Rest::Sleeping
        };
        self.rest_ticks = if sitting { 100 } else { 200 } + roll % 550;
    }
    fn rest_tick(&mut self, interrupt: bool) {
        if self.rest != Rest::Awake {
            if interrupt || self.rest_ticks == 0 {
                self.wake();
            } else {
                self.rest_ticks -= 1;
            }
        }
    }
    fn start_animation(&mut self, animation: Animation) {
        self.animation = animation;
        self.frame = 0;
    }
    fn advance_animation(&mut self) {
        if self.animation != Animation::None {
            self.frame += 1;
            if self.frame >= self.animation.length() {
                self.start_animation(Animation::None);
            }
        }
    }
    fn approach(&mut self, distance: f64, retaliating: bool) {
        if distance < 10. && retaliating {
            self.stealth = false;
        } else if distance > 20. {
            self.running = false;
            self.stealth = true;
        }
        if distance <= 20. {
            self.stealth = false;
            self.running = true;
        }
    }
    fn clear_combat(&mut self) {
        self.running = false;
        self.stealth = false;
        self.hold = None;
    }
}
fn white_chance(a: bool, b: bool) -> u64 {
    match (a, b) {
        (true, true) => 80,
        (false, false) => 10,
        _ => 40,
    }
}
fn bred(_: World<'_>, parent: Entity<'_>, other: Entity<'_>, child: Entity<'_>) {
    let mut s = State::load(child);
    s.white =
        super::random(100) < white_chance(State::load(parent).white, State::load(other).white);
    s.save(child);
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}
fn baby(mob: Entity<'_>) -> bool {
    mobs::require_lifecycle()
        .ok()
        .and_then(|l| l.age(mob))
        .is_some_and(|a| a < 0)
}
fn blessed(e: Entity<'_>) -> bool {
    effects::require()
        .ok()
        .and_then(|fx| fx.has_effect(e, BLESSING))
        == Some(true)
}

fn rally_bounds([x, y, z]: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    // ServerEvents.java uses Z for the upper X bound; AABB normalizes both corners.
    (
        [(x - 32.).min(z + 32.), y - 32., z - 32.],
        [(x - 32.).max(z + 32.), y + 32., z + 32.],
    )
}

pub(super) fn rally(world: World<'_>, player: Entity<'_>, target: Entity<'_>) {
    let (Ok(m), Ok(e), Ok(ai), Some(p), Some(t)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        player.view(),
        target.view(),
    ) else {
        return;
    };
    if !blessed(player)
        || m.allied(target, player)
        || m.kind(target) == Some(KIND)
        || t.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) == 0
    {
        return;
    }
    let Some(uuid) = m.uuid(target) else {
        return;
    };
    let (min, max) = rally_bounds(p.position);
    for id in e.entities_matching(
        world,
        min,
        max,
        player.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        e.with_entity(world, id, |tiger| {
            if m.kind(tiger) == Some(KIND)
                && tiger.flags() & entities::ENTITY_ALIVE != 0
                && !baby(tiger)
            {
                let mut state = State::load(tiger);
                state.clear_combat();
                state.target = Some((target.id(), uuid));
                state.target_origin = TargetOrigin::Other;
                state.save(tiger);
                ai.set_target(world, tiger, Some(target.id()));
            }
        });
    }
}

#[test]
fn blessing_rally_normalizes_release_search_box() {
    assert_eq!(
        rally_bounds([100., 64., 0.]),
        ([32., 32., -32.], [68., 96., 32.])
    );
    assert_eq!(
        rally_bounds([0., 64., 0.]),
        ([-32., 32., -32.], [32., 96., 32.])
    );
}
fn valid(m: mobs::Mobs, mob: Entity<'_>, t: Entity<'_>) -> bool {
    t.id() != mob.id()
        && t.is_attackable() == Some(true)
        && t.flags() & entities::ENTITY_ALIVE != 0
        && !matches!(m.game_mode(t), Some(1 | 3))
        && !m.allied(mob, t)
        && !blessed(t)
}
fn select(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(e), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(86.);
    let mut selected = None;
    let mut origin = s.target_origin;
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && hit != s.last_hit
        && mob.age().is_some_and(|age| age.saturating_sub(hit) <= 100)
    {
        s.last_hit = hit;
        let attacker = e
            .with_entity(world, id, |t| {
                (valid(m, mob, t) && m.kind(t) != Some(KIND))
                    .then(|| m.uuid(t).map(|u| (id, u)))
                    .flatten()
            })
            .flatten();
        if let Some(attacker) = attacker {
            if baby(mob) {
                if let Some(b) = mob.body() {
                    for other in e.entities_matching(
                        world,
                        [b.min[0] - range, b.min[1] - 10., b.min[2] - range],
                        [b.max[0] + range, b.max[1] + 10., b.max[2] + range],
                        mob.id(),
                        moddedmc_api::entities::ENTITY_HANGING
                            | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                    ) {
                        e.with_entity(world, other, |tiger| {
                            if m.kind(tiger) != Some(KIND)
                                || baby(tiger)
                                || tiger.flags() & entities::ENTITY_ALIVE == 0
                                || ai.target(tiger).is_some()
                                || !e
                                    .with_entity(world, id, |t| valid(m, tiger, t))
                                    .unwrap_or(false)
                            {
                                return;
                            }
                            let mut ally = State::load(tiger);
                            if ally.target.is_none() {
                                ally.target = Some(attacker);
                                ally.target_origin = TargetOrigin::Retaliation;
                                ally.anger = 800 + super::random(801) as u16;
                                ally.save(tiger);
                                ai.set_target(world, tiger, Some(id));
                            }
                        });
                    }
                }
            } else {
                selected = Some(attacker);
                origin = TargetOrigin::Retaliation;
                s.anger = 800 + super::random(801) as u16;
            }
        }
    }
    if !baby(mob) && selected.is_none() {
        selected = s.target.filter(|&(id, uuid)| {
            e.with_entity(world, id, |t| {
                valid(m, mob, t)
                    && m.uuid(t) == Some(uuid)
                    && t.view().is_some_and(|tv| {
                        origin.retained(dist2(v.position, tv.position), range, s.anger)
                    })
            })
            .unwrap_or(false)
        });
        if selected.is_none() {
            let player_roll = super::random(100) == 0;
            let prey_roll = super::random(220) == 0;
            if (player_roll || prey_roll)
                && let Ok(tags) = tags::require()
            {
                let mut best = range * range;
                let mut best_player = 16.;
                let mut player = None;
                for id in e.entities_matching(
                    world,
                    v.position.map(|p| p - range),
                    v.position.map(|p| p + range),
                    mob.id(),
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                ) {
                    if let Some(Some((d, uuid, is_player))) = e.with_entity(world, id, |t| {
                        if !valid(m, mob, t) {
                            return None;
                        }
                        let is_player = t.registry_id() == "minecraft:player";
                        let d = dist2(v.position, t.view()?.position);
                        if is_player && player_roll && d <= 16.
                            || !is_player
                                && prey_roll
                                && tags.contains(
                                    "entity_type",
                                    PREY,
                                    m.kind(t).unwrap_or_else(|| t.registry_id()),
                                )
                        {
                            Some((d, m.uuid(t)?, is_player))
                        } else {
                            None
                        }
                    }) {
                        if is_player && d <= best_player {
                            best_player = d;
                            player = Some((id, uuid));
                        } else if !is_player && d < best {
                            best = d;
                            selected = Some((id, uuid));
                        }
                    }
                }
                selected = player.or(selected);
                origin = if player.is_some() {
                    TargetOrigin::Player
                } else {
                    TargetOrigin::Other
                };
            }
        }
    }
    if selected != s.target {
        s.clear_combat();
        s.target = selected;
    }
    s.target_origin = if selected.is_some() {
        origin
    } else {
        TargetOrigin::Other
    };
    ai.set_target(world, mob, selected.map(|(id, _)| id));
}
fn leap_motion(from: [f64; 3], to: [f64; 3], eye: f64) -> [f64; 3] {
    let (x, z) = (to[0] - from[0], to[2] - from[2]);
    let len = x.hypot(z);
    let scale = if len * len > 1e-7 {
        dist2(from, to).sqrt().min(15.) * 0.2_f32 as f64 / len
    } else {
        1.
    };
    [
        x * scale,
        0.3_f32 as f64 + 0.1_f32 as f64 * (eye - from[1]).clamp(0., 2.),
        z * scale,
    ]
}
fn hit(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, amount: f32) {
    if let Ok(ai) = mob_ai::require()
        && ai.attack(world, mob, target.id(), amount)
        && target.flags() & entities::ENTITY_ALIVE == 0
        && let Ok(m) = mobs::require()
    {
        m.heal(mob, 5.);
    }
}
fn attack(world: World<'_>, mob: Entity<'_>, t: Entity<'_>, s: &mut State) {
    let (Ok(ai), Some(v), Some(tv)) = (mob_ai::require(), mob.view(), t.view()) else {
        return;
    };
    let distance = dist2(v.position, tv.position).sqrt();
    let width = t.body().map_or(0.6, |b| b.max[0] - b.min[0]);
    s.cooldown = s.cooldown.saturating_sub(1);
    s.approach(distance, s.anger > 0);
    if distance <= 20. && s.scared != Some(t.id()) {
        s.scared = Some(t.id());
        t.add_effect(FEAR, 100, 0, true, false);
        if let Ok(fx) = effects::require() {
            let height = t.body().map_or(1.8, |b| b.max[1] - b.min[1]);
            fx.particles(
                world,
                "minecraft:angry_villager",
                [
                    tv.position[0],
                    tv.position[1]
                        + t.eye_height().unwrap_or(height * 0.85)
                        + height * (0.15 + super::random(1000) as f64 * 0.00015),
                    tv.position[2],
                ],
                [0.1; 3],
                0.1,
                1,
            );
        }
    }
    if s.hold.is_none() && s.animation == Animation::None {
        if distance < 12. && v.on_ground && s.cooldown == 0 {
            s.start_animation(Animation::Leap);
            s.cooldown = 70;
        } else if (s.cooldown > 0 || mob.water_contact().is_some_and(|(w, _, _)| w))
            && distance < 4. + width
        {
            s.start_animation(if super::random(2) == 0 {
                Animation::PawLeft
            } else {
                Animation::PawRight
            });
        }
    }
    if let Some(time) = s.hold {
        s.running = false;
        s.stealth = false;
        ai.stop(mob);
        mob.set_pitch(0.);
        let yaw = f64::from(v.body_yaw).to_radians();
        let radius = 1. + width * 0.5;
        let at = [
            v.position[0] - radius * yaw.sin(),
            v.position[1] - 0.5,
            v.position[2] + radius * yaw.cos(),
        ];
        t.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: std::array::from_fn(|i| at[i] - tv.position[i]),
            ..Default::default()
        });
        if time % 20 == 0 {
            hit(world, mob, t, 5. + super::random(2) as f32);
        }
        s.hold = (distance <= 8. && time < 100).then_some(time + 1);
        return;
    }
    ai.look_at(mob, tv.position);
    match s.animation {
        Animation::Leap => {
            ai.stop(mob);
            let yaw = -((tv.position[0] - v.position[0])
                .atan2(tv.position[2] - v.position[2])
                .to_degrees()) as f32;
            mob.change(&EntityChange {
                mask: entities::SET_YAW | entities::SET_BODY_YAW,
                yaw,
                body_yaw: yaw,
                ..Default::default()
            });
            if (5..11).contains(&s.frame) && v.on_ground {
                mob.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: leap_motion(
                        v.position,
                        tv.position,
                        tv.position[1] + t.eye_height().unwrap_or(1.),
                    ),
                    ..Default::default()
                });
            }
            if distance < width + 3. && s.frame >= 15 {
                hit(world, mob, t, 2.);
                s.clear_combat();
                s.hold = Some(0);
            }
        }
        Animation::PawLeft | Animation::PawRight if s.frame == 8 && distance < width + 4. => {
            hit(world, mob, t, 7. + super::random(5) as f32);
        }
        _ => {}
    }
    if s.animation != Animation::Leap {
        ai.walk_to(mob, tv.position, if s.stealth { 0.75 } else { 1. });
    }
}
fn meat(id: &str) -> bool {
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
            | "alexsmobs:moose_ribs"
            | "alexsmobs:cooked_moose_ribs"
            | "alexsmobs:lobster_tail"
            | "alexsmobs:cooked_lobster_tail"
            | "alexsmobs:kangaroo_meat"
            | "alexsmobs:cooked_kangaroo_meat"
            | "alexsmobs:kangaroo_burger"
            | "alexsmobs:raw_catfish"
            | "alexsmobs:cooked_catfish"
            | "alexsmobs:flying_fish"
    )
}
fn blessing_chance(id: &str) -> u64 {
    match id {
        "minecraft:porkchop" | "minecraft:cooked_porkchop" => 40,
        "minecraft:chicken" | "minecraft:cooked_chicken" => 30,
        _ => 10,
    }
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
        item.age().is_some_and(|a| a > 10)
            && st
                .entity_stack(item)
                .and_then(|b| super::pack2_items::item(&b))
                .is_some_and(|id| meat(&id))
    };
    if phase == goal_phase::STOP {
        s.food = None;
        s.food_walk = 0;
        ai.stop(mob);
        return false;
    }
    if mob.vehicle().is_some()
        || !m.passengers(mob).is_empty()
        || equipment::require().is_ok_and(|eq| {
            eq.living_held_item(mob, true)
                .is_some_and(|id| id != "minecraft:air")
        })
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if super::random(10) != 0 && world.game_time().is_none_or(|t| t % 10 != 0) {
            return false;
        }
        let center = v.position.map(|p| p + 0.5);
        s.food = e
            .entities_matching(
                world,
                center.map(|p| p - 9.),
                center.map(|p| p + 9.),
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .filter_map(|id| {
                e.with_entity(world, id, |item| {
                    eligible(item)
                        .then(|| item.view().map(|iv| (id, dist2(v.position, iv.position))))
                        .flatten()
                })
                .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);
        if s.food.is_some() {
            s.wake();
        }
    }
    let Some(id) = s.food else {
        return false;
    };
    e.with_entity(world, id, |item| {
        if !eligible(item) {
            return false;
        }
        let Some(iv) = item.view() else {
            return false;
        };
        if phase == goal_phase::CONTINUE && !ai.navigating(mob) {
            return false;
        }
        if matches!(phase, goal_phase::START | goal_phase::TICK) {
            s.wake();
            if s.food_walk == 0 {
                ai.walk_to(mob, iv.position, 1.);
                s.food_walk = 30 + super::random(40) as u8;
            } else {
                s.food_walk -= 1;
            }
            if dist2(v.position, iv.position) < 3.
                && let Some(b) = st.entity_stack(item)
                && let Some(name) = super::pack2_items::item(&b)
            {
                let thrower = st.thrower(item);
                if st.take_one(item, &b).is_some() {
                    m.heal(mob, 5.);
                    if let Ok(fx) = effects::require() {
                        fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
                        fx.play_entity_sound(
                            world,
                            mob.id(),
                            "minecraft:entity.cat.eat",
                            7,
                            1.,
                            1.,
                        );
                    }
                    if super::random(100) < blessing_chance(&name)
                        && let Some(uuid) = thrower
                    {
                        let granted = e
                            .with_entity_uuid(world, uuid, |_, player| {
                                player.registry_id() == "minecraft:player"
                                    && player.add_effect(BLESSING, 12000, 0, false, true)
                            })
                            .unwrap_or(false);
                        if granted {
                            s.target = None;
                            s.target_origin = TargetOrigin::Other;
                            s.anger = 0;
                            s.clear_combat();
                            ai.set_target(world, mob, None);
                        }
                    }
                    s.food = None;
                    ai.stop(mob);
                }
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
                select(world, mob, &mut s);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        MELEE => {
            if phase == goal_phase::STOP {
                s.clear_combat();
                if let Ok(ai) = mob_ai::require() {
                    ai.stop(mob);
                }
                false
            } else if !baby(mob)
                && s.food.is_none()
                && let Some((id, uuid)) = s.target
                && let (Ok(e), Ok(m)) = (entities::require(), mobs::require())
            {
                e.with_entity(world, id, |t| {
                    if !valid(m, mob, t) || m.uuid(t) != Some(uuid) {
                        return false;
                    }
                    if phase == goal_phase::TICK {
                        s.wake();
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
    if !click
        .stack
        .read()
        .and_then(|b| super::pack2_items::item(&b))
        .is_some_and(|id| super::pack2_items::tagged(BREED, &id))
    {
        return UseResult::Pass;
    }
    if m.feed_breeding(mob, player, &mut click.stack) {
        let mut s = State::load(mob);
        s.wake();
        s.save(mob);
        UseResult::Success
    } else {
        UseResult::Fail
    }
}
pub fn hurt(world: World<'_>, mob: Entity<'_>) {
    if let (Ok(ai), Ok(e)) = (mob_ai::require(), entities::require())
        && let Some(id) = ai.damage_source().map(|(id, _)| id).or_else(|| {
            ai.last_hurt_by(mob).and_then(|(id, hit)| {
                mob.age()
                    .is_some_and(|age| age.saturating_sub(hit) <= 1)
                    .then_some(id)
            })
        })
        && id >= 0
    {
        e.with_entity(world, id, |t| t.remove_effect(BLESSING));
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed) in [
            (native::SWIM, 1, 1.),
            (native::FOLLOW_PARENT, 6, 1.1),
            (native::WANDER, 7, 1.),
            (native::LOOK_AROUND, 8, 1.),
        ] {
            goals.add(mob, kind, priority, speed, "");
        }
        goals.add(mob, native::LOOK_AT_ENTITY, 8, 25., "minecraft:player");
        if baby(mob) {
            goals.add(mob, native::ESCAPE_DANGER, 2, 1.25, "");
        }
    }
    if !baby(mob)
        && mobs::require_lifecycle().ok().and_then(|l| l.age(mob)) == Some(0)
        && mob.age().is_some_and(|a| a == 1 || a % 20 == 0)
        && let Ok(goals) = mob_ai::require_goal_control()
    {
        goals.remove(mob, native::ESCAPE_DANGER, Some(2));
    }
    s.anger = s.anger.saturating_sub(1);
    // The native carrier's ambient interval is fixed. Use the source's
    // anger-dependent reset and the vanilla escalating ambient roll here.
    if (super::random(1000) as i32) < s.ambient_time {
        s.ambient_time = if s.anger > 0 { -40 } else { -80 };
        if !s.stealth
            && let Ok(fx) = effects::require()
        {
            fx.play_sound(
                world,
                v.position,
                if s.anger > 0 {
                    "alexsmobs:tiger_angry"
                } else {
                    "alexsmobs:tiger_idle"
                },
                7,
                1.,
                1.,
            );
        }
    } else {
        s.ambient_time = s.ambient_time.saturating_add(1);
    }
    let wet = mob.water_contact().is_some_and(|(w, _, _)| w);
    let interrupted =
        s.target.is_some() || s.food.is_some() || wet || m.is_in_love(mob) == Some(true);
    s.rest_tick(interrupted);
    let still =
        dist2(v.motion, [0.; 3]) < 0.03 && s.animation == Animation::None && s.rest == Rest::Awake;
    if still && !interrupted && super::random(100) == 0 {
        s.start_rest(super::random(2) == 0, super::random(550) as u16);
    }
    if still && s.rest == Rest::Awake && super::random(100) == 0 {
        s.start_animation(Animation::Tail);
    }
    if s.rest != Rest::Awake || s.hold.is_some() {
        ai.stop(mob);
    }
    if let Ok(h) = mobs::require_health() {
        let speed = if s.running { RUN } else { WALK };
        if mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.attribute_base(mob, "minecraft:movement_speed"))
            != Some(speed)
        {
            h.set_attribute(mob, "minecraft:movement_speed", speed);
            mob.set_step_height(if s.running { 1. } else { 0.6 });
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        let pose = match (s.rest, s.hold, s.animation, s.stealth) {
            (Rest::Sitting, _, _, _) => "sitting",
            (Rest::Sleeping, _, _, _) => "sleeping",
            (_, Some(_), _, _) => "holding",
            (_, _, Animation::Leap, _) => "leaping",
            (_, _, Animation::PawLeft, _) => "attack_left",
            (_, _, Animation::PawRight, _) => "attack_right",
            (_, _, Animation::Tail, _) => "tail_flick",
            (_, _, _, true) => "stealth",
            _ => "",
        };
        let variant = match (s.white, s.rest, s.anger > 0) {
            (true, Rest::Sleeping, _) => "white_sleeping",
            (false, Rest::Sleeping, _) => "sleeping",
            (true, _, true) => "white_angry",
            (false, _, true) => "angry",
            (true, _, false) => "white",
            _ => "",
        };
        p.set(world, mob, pose, variant);
    }
    s.advance_animation();
    s.save(mob);
}
pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let s = State::load(mob);
    (s.rest != Rest::Awake || s.hold.is_some()).then_some([0.; 3])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approach_and_leap_match_source() {
        let mut s = State::default();
        s.approach(20.01, false);
        assert!(s.stealth && !s.running);
        s.approach(20., false);
        assert!(s.running && !s.stealth);
        let v = leap_motion([0.; 3], [3., 0., 4.], 3.);
        assert!(
            (v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.5).abs() < 1e-6 && (v[2] - 0.8).abs() < 1e-6
        );
    }
    #[test]
    fn target_retention_respects_player_and_anger_boundaries() {
        assert!(TargetOrigin::Player.retained(16., 86., 0));
        assert!(!TargetOrigin::Player.retained(16.01, 86., 0));
        assert!(TargetOrigin::Other.retained(86. * 86., 86., 0));
        assert!(TargetOrigin::Retaliation.retained(100., 86., 1));
        assert!(!TargetOrigin::Retaliation.retained(100., 86., 0));
    }
    #[test]
    fn rest_and_animation_bounds() {
        let mut s = State::default();
        s.start_rest(true, 549);
        assert_eq!(s.rest_ticks, 649);
        s.start_rest(false, 549);
        assert_eq!(s.rest_ticks, 749);
        s.rest_tick(true);
        assert_eq!(s.rest, Rest::Awake);
        for animation in [
            Animation::PawLeft,
            Animation::PawRight,
            Animation::Leap,
            Animation::Tail,
        ] {
            s.start_animation(animation);
            for _ in 1..animation.length() {
                s.advance_animation();
                assert_eq!(s.animation, animation);
            }
            s.advance_animation();
            assert_eq!(s.animation, Animation::None);
        }
    }
    #[test]
    fn variants_and_food() {
        assert_eq!(
            [
                white_chance(false, false),
                white_chance(true, false),
                white_chance(true, true)
            ],
            [10, 40, 80]
        );
        assert_eq!(
            [
                blessing_chance("minecraft:porkchop"),
                blessing_chance("minecraft:cooked_chicken"),
                blessing_chance("minecraft:beef")
            ],
            [40, 30, 10]
        );
        assert!(!meat("minecraft:rotten_flesh"));
        let s = State {
            white: true,
            hold: Some(60),
            anger: 1200,
            ..Default::default()
        };
        assert_eq!(
            serde_json::from_slice::<State>(&serde_json::to_vec(&s).unwrap()).unwrap(),
            s
        );
    }
}
