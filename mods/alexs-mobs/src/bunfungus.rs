//! Bunfungus, Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:bunfungus";
const TRANSFORM_TICKS: u8 = 50;
pub const TARGET: u64 = 0x4255_4e01;
pub const MELEE: u64 = 0x4255_4e02;
pub const BEG: u64 = 0x4255_4e03;
pub const WANDER: u64 = 0x4255_4e04;
pub const LEAP: u64 = 0x4255_4e05;
const FOOD: &str = "alexsmobs:bunfungus_foodstuffs";
const IGNORE: &str = "alexsmobs:bunfungus_ignores";
const IGNORE_AOE: &str = "alexsmobs:bunfungus_ignore_aoe_attacks";
const ATTRIBUTES: &[(&str, f64)] = &[
    ("minecraft:max_health", 80.),
    ("minecraft:attack_damage", 8.),
    ("minecraft:follow_range", 32.),
    ("minecraft:movement_speed", 0.21_f32 as f64),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Slam,
    Belly,
    Eat,
}
impl Animation {
    fn length(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Belly => 10,
            Self::Slam | Self::Eat => 20,
        }
    }
    fn strike(self, frame: u8, distance: f64) -> bool {
        frame == 5
            && match self {
                Self::Belly => distance < 3.5,
                Self::Slam => distance < 2.5,
                _ => false,
            }
    }
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    sleeping: bool,
    begging: bool,
    carroted: bool,
    food: bool,
    animation: Animation,
    frame: u8,
    jump_cooldown: u8,
    jumped: bool,
    beg_delay: u8,
    last_hit: Option<i32>,
    initialized: bool,
    transforms_in: u8,
    look_goals: bool,
    ambient_time: i32,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached(mob)
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        crate::save_mob_state_cached(mob, self)
    }
    fn from_rabbit() -> Self {
        Self {
            transforms_in: TRANSFORM_TICKS,
            ..Self::default()
        }
    }
    // EntityBunfungus.canUseComplexAI and travel use the same gate. Do not
    // disable floating, looking at a held carrot, target selection or combat.
    fn can_use_complex_ai(&self) -> bool {
        self.transforms_in == 0 && !self.sleeping
    }
    fn advance_form(&mut self, first_tick: bool) {
        // TRANSFORMS_IN is synchronized but not written to the Java save.
        // An initialized carrier at age one is a newly loaded instance.
        self.transforms_in = if first_tick && self.initialized {
            0
        } else {
            self.transforms_in.saturating_sub(1)
        };
    }
    fn start(&mut self, animation: Animation) {
        self.animation = animation;
        self.frame = 0;
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.frame += 1;
            if self.frame >= self.animation.length() {
                self.start(Animation::None);
            }
        }
    }
    fn defends(&self, player: bool) -> bool {
        !player || self.carroted
    }
}
pub fn defends(mob: Entity<'_>, attacker: Entity<'_>) -> bool {
    State::load(mob).defends(attacker.registry_id() == "minecraft:player")
}
pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | MELEE | BEG | WANDER | LEAP)
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::Surface)?;
    content::require()?.require_extension(WorldExtension::Survival)?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    entities::require()?.require_extension(EntitiesExtension::EnemyClass)?;
    entities::require()?.require_extension(EntitiesExtension::DisplayName)?;
    entities::require()?.require_extension(EntitiesExtension::EntityEvents)?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    mobs::require()?.require_extension(mobs::MobsExtension::ConversionSpawn)?;
    mobs::require_lifecycle()?.require_monster_class()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    mobs::require_loot()?.require_select_default()?;
    mob_ai::require_goal_control()?;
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
            carrier: "minecraft:iron_golem",
            attributes: ATTRIBUTES,
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.85, 2.1, 1.785], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:mushroom_fields|terralith:mirage_isles",
            category: SpawnCategory::Creature,
            weight: 3,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    for (key, priority, controls) in [
        (TARGET, 2, goal_control::TARGET),
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (BEG, 2, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 3, goal_control::MOVE),
        (LEAP, 4, goal_control::MOVE | goal_control::JUMP),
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
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:bunfungus_hurt",
        "alexsmobs:bunfungus_hurt",
        "",
    )
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/bunfungus");
    }
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world.block_solid(Pos {
        y: check.position.y - 1,
        ..check.position
    }) == Some(true)
        && super::config::spawn_allowed(super::mungus::KIND)
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn wet(mob: Entity<'_>) -> bool {
    mob.water_contact()
        .is_some_and(|(water, underwater, _)| water || underwater)
}
fn tagged(tag: &str, id: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains("entity_type", tag, id))
}
fn valid(mob: Entity<'_>, target: Entity<'_>) -> bool {
    target.id() != mob.id()
        && target.flags() & entities::ENTITY_ALIVE != 0
        && mob_ai::require_goal_control().is_ok_and(|g| {
            g.target_predicates(mob, target.id()) & abi::native_target_predicate::CAN_ATTACK != 0
        })
}
fn enemy(target: Entity<'_>) -> bool {
    let id = mobs::require()
        .ok()
        .and_then(|m| m.kind(target))
        .unwrap_or_else(|| target.registry_id());
    target.is_enemy() == Some(true)
        && id != "minecraft:creeper"
        && !(matches!(id, "minecraft:guardian" | "minecraft:elder_guardian") && wet(target))
        && !tagged(IGNORE, id)
}
fn aoe_eligible(is_target: bool, monster: bool, ignored: bool) -> bool {
    (is_target || monster) && !ignored
}
fn nearest(
    world: World<'_>,
    mob: Entity<'_>,
    predicate: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3], f64)> {
    let v = mob.view()?;
    let es = entities::require().ok()?;
    let mut best = None;
    for id in es.entities_matching(
        world,
        v.position.map(|x| x - 32.),
        v.position.map(|x| x + 32.),
        mob.id(),
        entities::ENTITY_HANGING | entities::ENTITY_PUSH_IGNORED | entities::ENTITY_NON_LIVING,
    ) {
        if let Some(Some((p, d))) = es.with_entity(world, id, |t| {
            if !predicate(t) {
                return None;
            }
            let p = t.view()?.position;
            let d = dist2(v.position, p);
            (d <= 1024.).then_some((p, d))
        }) && best.is_none_or(|(_, _, old)| d < old)
        {
            best = Some((id, p, d));
        }
    }
    best
}
fn select(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require()) else {
        return;
    };
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        if es
            .with_entity(world, id, |t| valid(mob, t))
            .unwrap_or(false)
        {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if let Some(id) = ai.target(mob) {
        if es
            .with_entity(world, id, |t| valid(mob, t))
            .unwrap_or(false)
        {
            return;
        }
        ai.set_target(world, mob, None);
    }
    if super::random(5) == 0 {
        ai.set_target(
            world,
            mob,
            nearest(world, mob, |t| valid(mob, t) && enemy(t)).map(|(id, _, _)| id),
        );
    }
}
fn leap(from: [f64; 3], to: [f64; 3], old: [f64; 3]) -> [f64; 3] {
    let (x, z) = (to[0] - from[0], to[2] - from[2]);
    let len = x.hypot(z);
    if len * len > 1e-7 {
        [
            x / len * 0.9 + old[0] * 0.8,
            0.6_f32 as f64,
            z / len * 0.9 + old[2] * 0.8,
        ]
    } else {
        [x, 0.6_f32 as f64, z]
    }
}
fn launch(from: [f64; 3], to: [f64; 3], force: f64, up: f64) -> [f64; 3] {
    let (x, z) = (to[0] - from[0], to[2] - from[2]);
    let d = (x * x + z * z).max(0.001);
    [x / d * force, up, z / d * force]
}
fn melee(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, s: &mut State) {
    let (Ok(ai), Some(v), Some(t)) = (mob_ai::require(), mob.view(), target.view()) else {
        return;
    };
    s.sleeping = false;
    s.jump_cooldown = s.jump_cooldown.saturating_sub(1);
    let d =
        dist2(v.position, t.position).sqrt() - target.body().map_or(0.6, |b| b.max[0] - b.min[0]);
    ai.look_at(mob, t.position);
    if d < 2. {
        if s.jumped {
            if !v.on_ground {
                ai.attack(world, mob, target.id(), 10.);
            }
            s.jumped = false;
        } else if s.animation == Animation::None {
            s.start(if super::random(2) == 0 {
                Animation::Slam
            } else {
                Animation::Belly
            });
        }
    } else if d < 5.
        || s.jump_cooldown > 0
        || wet(mob)
        || mob_ai::require_goal_control().is_ok_and(|g| {
            g.target_predicates(mob, target.id()) & abi::native_target_predicate::LINE_OF_SIGHT == 0
        })
    {
        ai.walk_to(mob, t.position, 1.);
    } else {
        ai.stop(mob);
        if v.on_ground {
            let motion = leap(v.position, t.position, v.motion);
            mob.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion,
                ..Default::default()
            });
            s.jumped = true;
            s.jump_cooldown = 10;
        }
    }
}
fn strike(world: World<'_>, mob: Entity<'_>, target: i32, animation: Animation, frame: u8) {
    let (Ok(es), Ok(ai), Some(v), Some(body)) = (
        entities::require(),
        mob_ai::require(),
        mob.view(),
        mob.body(),
    ) else {
        return;
    };
    if !es
        .with_entity(world, target, |t| {
            t.view()
                .is_some_and(|t| animation.strike(frame, dist2(v.position, t.position).sqrt()))
        })
        .unwrap_or(false)
    {
        return;
    }
    let mut hit = false;
    for id in es.entities_matching(
        world,
        body.min.map(|p| p - 2.),
        body.max.map(|p| p + 2.),
        mob.id(),
        entities::ENTITY_HANGING | entities::ENTITY_PUSH_IGNORED | entities::ENTITY_NON_LIVING,
    ) {
        es.with_entity(world, id, |t| {
            let kind = mobs::require()
                .ok()
                .and_then(|m| m.kind(t))
                .unwrap_or_else(|| t.registry_id());
            let monster = mobs::require_lifecycle()
                .ok()
                .and_then(|lifecycle| lifecycle.monster_class(t))
                == Some(true);
            if !aoe_eligible(id == target, monster, tagged(IGNORE_AOE, kind)) {
                return;
            }
            let Some(tv) = t.view() else {
                return;
            };
            if animation == Animation::Belly && tv.on_ground {
                let push = launch(
                    v.position,
                    tv.position,
                    6. + super::random(1000) as f64 * 0.002,
                    0.6 + super::random(1000) as f64 * 0.0007,
                );
                t.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: std::array::from_fn(|i| tv.motion[i] + push[i]),
                    ..Default::default()
                });
            } else if animation == Animation::Slam {
                let (x, z) = (
                    tv.position[0] - v.position[0],
                    tv.position[2] - v.position[2],
                );
                let n = x.hypot(z).max(0.001);
                t.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: [
                        tv.motion[0] + x / n * 0.2,
                        tv.motion[1],
                        tv.motion[2] + z / n * 0.2,
                    ],
                    ..Default::default()
                });
            }
            ai.attack(world, mob, id, 8.);
            hit = true;
        });
    }
    if hit {
        super::desert::mob_sound(world, mob, "alexsmobs:bunfungus_attack", 1.);
    }
}
fn carrot(player: Entity<'_>) -> bool {
    [Some(40), player.player_selected_slot()]
        .into_iter()
        .flatten()
        .any(|slot| player.player_inventory_item(slot).as_deref() == Some("minecraft:carrot"))
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let result = match key {
        TARGET => {
            if phase == goal_phase::TICK {
                select(world, mob, &mut s);
            }
            true
        }
        MELEE => {
            if phase == goal_phase::STOP {
                s.jumped = false;
                ai.stop(mob);
                false
            } else if let Some(id) = ai.target(mob) {
                es.with_entity(world, id, |t| {
                    if !valid(mob, t) {
                        return false;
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
        BEG => {
            if phase == goal_phase::STOP {
                s.begging = false;
                s.beg_delay = 100;
                ai.stop(mob);
                false
            } else if !s.food && s.beg_delay == 0 {
                // Java selects the nearest player first, then tests their hands.
                if let Some((id, p, d)) = nearest(world, mob, |t| {
                    t.registry_id() == "minecraft:player" && t.flags() & entities::ENTITY_ALIVE != 0
                }) {
                    if es.with_entity(world, id, carrot).unwrap_or(false) {
                        if phase == goal_phase::TICK {
                            s.sleeping = false;
                            ai.look_at(mob, p);
                            if d < 12. {
                                ai.stop(mob);
                                s.begging = true;
                            } else {
                                ai.walk_to(mob, p, 1.);
                            }
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            }
        }
        WANDER | LEAP => {
            if phase == goal_phase::STOP {
                ai.stop(mob);
                false
            } else if !s.can_use_complex_ai() || s.begging || ai.target(mob).is_some() {
                false
            } else if phase == goal_phase::CAN_START {
                super::random(60) == 0 && (key == WANDER || v.on_ground)
            } else if phase == goal_phase::START {
                let p = [
                    v.position[0] + super::random(33) as f64 - 16.,
                    v.position[1] + super::random(15) as f64 - 7.,
                    v.position[2] + super::random(33) as f64 - 16.,
                ];
                if key == WANDER {
                    ai.walk_to(mob, p, 1.);
                } else {
                    mob.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: leap(v.position, p, v.motion),
                        ..Default::default()
                    });
                }
                true
            } else {
                key == WANDER && ai.navigating(mob)
            }
        }
        _ => false,
    };
    s.save(mob);
    result
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let Some(mob) = click.mob else {
        return UseResult::Pass;
    };
    let Some(item) = click
        .stack
        .read()
        .and_then(|b| super::pack2_items::item(&b))
    else {
        return UseResult::Pass;
    };
    if !super::pack2_items::tagged(FOOD, &item) {
        return UseResult::Pass;
    }
    let mut s = State::load(mob);
    if s.food {
        return UseResult::Pass;
    }
    s.food = true;
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}
// ServerEvents.onInteractWithEntity uses Rabbit.convertTo rather than a
// generic spawn. Publish the replacement's initial state before retiring
// the source. The current SDK exposes a plain display name, not its styling.
pub(super) fn convert_rabbit(world: World<'_>, rabbit: Entity<'_>) -> bool {
    let (Some(view), Ok(mobs), Ok(entities)) =
        (rabbit.view(), mobs::require(), entities::require())
    else {
        return false;
    };
    if rabbit.flags() & entities::ENTITY_ALIVE == 0 {
        return false;
    }
    let name = rabbit
        .display_name()
        .filter(|n| !matches!(n.as_str(), "" | "Rabbit" | "entity.minecraft.rabbit"));
    let Some(id) = mobs.spawn_conversion(world, KIND, view.position) else {
        return false;
    };
    entities
        .with_entity(world, id, |grown| {
            let facing = EntityChange {
                mask: entities::SET_YAW | entities::SET_HEAD_YAW | entities::SET_BODY_YAW,
                yaw: view.yaw,
                head_yaw: view.yaw,
                body_yaw: view.yaw,
                ..Default::default()
            };
            if !State::from_rabbit().save(grown)
                || !mobs.make_persistent(grown)
                || !grown.change(&facing)
                || !grown.set_pitch(view.pitch)
                || name.as_ref().is_some_and(|n| {
                    grown.set_custom_name(&serde_json::json!({"text":n}).to_string()) != Some(true)
                })
                || !rabbit.discard()
            {
                grown.discard();
                return false;
            }
            true
        })
        .unwrap_or(false)
}

pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (!State::load(mob).can_use_complex_ai()).then_some([0.; 3])
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    let age = mob.age().unwrap_or(0);
    let initialize = !s.initialized || age == 1;
    s.advance_form(age == 1);
    if initialize {
        m.make_persistent(mob);
        if let Ok(g) = mob_ai::require_goal_control() {
            g.add(mob, native::SWIM, 0, 1., "");
        }
        s.look_goals = false;
        s.initialized = true;
    }
    s.beg_delay = s.beg_delay.saturating_sub(1);
    if age % 40 == 0 {
        m.heal(mob, 1.);
    }
    if let Some(target) = ai.target(mob) {
        s.sleeping = false;
        if s.frame == 5 {
            strike(world, mob, target, s.animation, s.frame);
        }
    }
    if s.animation == Animation::None && s.food {
        s.start(Animation::Eat);
    }
    if s.animation == Animation::Eat {
        if s.frame.is_multiple_of(4) {
            super::desert::mob_sound(world, mob, "minecraft:entity.generic.eat", 1.);
            if let Ok(fx) = effects::require() {
                fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
            }
        }
        if s.frame >= 18 && s.food {
            s.food = false;
            s.carroted = true;
            mob.add_effect("minecraft:strength", 1000, 0, false, true);
            mob.add_effect("minecraft:regeneration", 1000, 1, false, true);
            m.heal(mob, 8.);
        }
    }
    let day = world
        .day_time()
        .is_some_and(|t| !t.fixed_time && t.ticks.rem_euclid(24000) < 12000);
    if day && ai.target(mob).is_none() && !s.begging && !wet(mob) {
        if age % 10 == 0 && super::random(300) == 0 {
            s.sleeping = true;
            ai.stop(mob);
        }
    } else {
        s.sleeping = false;
    }
    // The release wraps just the two look goals, wander and random leap
    // in canUseComplexAI. The native selector owns the two look goals.
    if s.look_goals != s.can_use_complex_ai()
        && let Ok(g) = mob_ai::require_goal_control()
    {
        s.look_goals = s.can_use_complex_ai();
        if s.look_goals {
            g.add(mob, native::LOOK_AT_ENTITY, 9, 10., "minecraft:player");
            g.add(mob, native::LOOK_AROUND, 10, 1., "");
        } else {
            g.remove(mob, native::LOOK_AT_ENTITY, Some(9));
            g.remove(mob, native::LOOK_AROUND, Some(10));
        }
    }
    if (super::random(1000) as i32) < s.ambient_time {
        s.ambient_time = -80;
        if !s.sleeping {
            super::desert::mob_sound(world, mob, "alexsmobs:bunfungus_idle", 1.);
        }
    } else {
        s.ambient_time = s.ambient_time.saturating_add(1);
    }
    if let Ok(presentation) = mobs::require_presentation() {
        let pose = match s.animation {
            Animation::Eat => "eat",
            Animation::Belly => "belly",
            Animation::Slam => "slam",
            Animation::None if s.sleeping => "sleeping",
            Animation::None if s.begging => "begging",
            Animation::None if !v.on_ground && v.motion[1] > 0.0 => "jumping",
            Animation::None if !v.on_ground => "falling",
            Animation::None => "",
        };
        let variant = if s.sleeping { "sleeping" } else { "" };
        presentation.set(world, mob, pose, variant);
        let progress = f32::from(s.transforms_in.min(TRANSFORM_TICKS)) / f32::from(TRANSFORM_TICKS);
        super::primate_rigs::root(world, mob, 1.0 - 0.7 * progress, [0.0; 3]);
    }
    s.advance();
    s.save(mob);
}

#[cfg(test)]
mod tests {
    use super::State;

    #[test]
    fn only_conversion_suppresses_complex_goals_for_fifty_ticks() {
        assert!(State::default().can_use_complex_ai());
        let mut state = State::from_rabbit();
        for tick in 1..=50 {
            assert!(!state.can_use_complex_ai());
            state.advance_form(tick == 1);
            state.initialized = true;
        }
        assert!(state.can_use_complex_ai());
        state.sleeping = true;
        assert!(!state.can_use_complex_ai());
        state.advance_form(false);
        state.sleeping = false;
        assert!(state.can_use_complex_ai());
    }

    #[test]
    fn reloaded_bunfungus_does_not_replay_the_temporary_rabbit_form() {
        let mut state = State::from_rabbit();
        state.advance_form(true);
        state.initialized = true;
        let mut loaded: State =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        loaded.advance_form(true);
        assert!(loaded.can_use_complex_ai());
    }
}
