//! Skunk from Alex's Mobs 1.22.9 (EntitySkunk and its inner SprayGoal).
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:skunk";
const SPRAYED: &str = "alexsmobs:skunk_spray";
pub const SPRAY: u64 = 0x534b_5501;
pub const PANIC: u64 = 0x534b_5502;
pub const TEMPT: u64 = 0x534b_5503;
pub const AVOID: u64 = 0x534b_5504;
pub const WANDER: u64 = 0x534b_5505;
const FOOD: &str = "alexsmobs:skunk_breedables";
const FEARS: &str = "alexsmobs:skunk_fears";
const BIOMES: &str = "#minecraft:is_overworld&#minecraft:is_forest&!#minecraft:is_savanna&!#forge:is_cold/overworld&!minecraft:sparse_jungle|minecraft:cherry_grove|terralith:birch_taiga|terralith:blooming_valley|terralith:mirage_isles|terralith:lavender_valley|terralith:lavender_forest|terralith:moonlight_grove|terralith:moonlight_valley|terralith:sakura_grove|terralith:sakura_valley|terralith:temperate_highlands";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    harassment: u16,
    cooldown: u16,
    remaining: u8,
    progress: u8,
    actual: u8,
    spray_at: Option<[f64; 3]>,
    fleeing: Option<[f64; 3]>,
    threat: Option<i32>,
    panic_stamp: Option<i32>,
    tempt_delay: u16,
}
impl State {
    fn can_tempt(&mut self) -> bool {
        if self.tempt_delay == 0 {
            return true;
        }
        self.tempt_delay -= 1;
        false
    }
    fn load(e: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(e))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, e: Entity<'_>) {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(e, &b);
        }
    }
    fn harass(&mut self, amount: u16) {
        self.harassment = self.harassment.saturating_add(amount);
    }
    fn flee_tick(&mut self, key: u64, threat: Option<[f64; 3]>) {
        self.harass(if key == PANIC { 10 } else { 4 });
        if key == AVOID
            && let Some(at) = threat
        {
            self.spray_at = Some(at);
        }
    }
    fn advance(&mut self, adult: bool, cooldown_roll: u64, duration_roll: u64) -> bool {
        let mut sound = false;
        if self.remaining > 0 {
            self.progress = (self.progress + 1).min(5);
            self.remaining -= 1;
            sound = self.remaining > 0 && self.remaining.is_multiple_of(6);
        }
        if self.remaining == 0 {
            self.progress = self.progress.saturating_sub(1);
        }
        if self.harassment > 200 && self.cooldown == 0 && adult {
            self.harassment = 0;
            self.cooldown = 200 + (cooldown_roll % 200) as u16;
            self.remaining = 60 + (duration_roll % 60) as u8;
        }
        self.harassment = self.harassment.saturating_sub(1);
        self.cooldown = self.cooldown.saturating_sub(1);
        sound
    }
    fn spray_pulse(&mut self, roll: u64) -> bool {
        if self.progress < 5 {
            return false;
        }
        let pulse = self.actual > 10 && roll.is_multiple_of(2);
        self.actual = self.actual.saturating_add(1);
        pulse
    }
}

fn wrap(yaw: f32) -> f32 {
    (yaw + 180.).rem_euclid(360.) - 180.
}
fn spray_yaw(at: [f64; 3], threat: [f64; 3]) -> f32 {
    wrap((at[2] - threat[2]).atan2(at[0] - threat[0]).to_degrees() as f32 - 90.)
}
fn rear(yaw: f32, pitch: f32, length: f64) -> [f64; 3] {
    let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    [length * cp * sy, length * sp, -length * cp * cy]
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn spray_bounds(from: [f64; 3], to: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let top = add(to, [0., 1.5, 0.]);
    (
        std::array::from_fn(|i| from[i].min(top[i]) - 1.),
        std::array::from_fn(|i| from[i].max(top[i]) + 1.),
    )
}
fn position(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    entities::require()
        .ok()?
        .with_entity(world, id, |e| e.view().map(|v| v.position))
        .flatten()
}
fn food(id: &str) -> bool {
    items::tagged(FOOD, id)
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Some(id)) = (
        click.mob,
        click.player,
        mobs::require(),
        click.stack.read().and_then(|b| items::item(&b)),
    ) else {
        return UseResult::Pass;
    };
    if food(&id) && m.feed_breeding(mob, player, &mut click.stack) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && e.flags() & entities::ENTITY_ALIVE != 0
            && mobs::require().ok().and_then(|m| m.game_mode(e)) != Some(3)
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| e.player_inventory_item(slot).is_some_and(|id| food(&id)))
    })
}
fn feared(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let (Ok(m), Ok(t), Ok(g)) = (
        mobs::require(),
        tags::require(),
        mob_ai::require_goal_control(),
    ) else {
        return None;
    };
    items::nearest(world, mob, 10., |e| {
        let id = m.kind(e).unwrap_or_else(|| e.registry_id());
        e.flags() & entities::ENTITY_ALIVE != 0
            && !matches!(m.game_mode(e), Some(1 | 3))
            && t.contains("entity_type", FEARS, id)
            && g.target_predicates(mob, e.id()) & mob_ai::native_target_predicate::LINE_OF_SIGHT
                != 0
    })
}
fn flee_destination(at: [f64; 3], threat: [f64; 3]) -> [f64; 3] {
    let dx = at[0] - threat[0];
    let dz = at[2] - threat[2];
    let scale = 16. / dx.hypot(dz).max(0.1);
    [at[0] + dx * scale, at[1], at[2] + dz * scale]
}

fn avoid_speed(distance: Option<f64>) -> f64 {
    // AvoidEntityGoal takes the far speed first and the near speed second.
    if distance.is_some_and(|d| d < 7.) {
        1.1
    } else {
        1.3
    }
}

fn spray(world: World<'_>, mob: Entity<'_>, v: abi::EntityView) {
    let (Ok(es), Ok(fx), Ok(m)) = (entities::require(), effects::require(), mobs::require()) else {
        return;
    };
    let eye = add(v.position, [0., 0.65 * 0.85, 0.]);
    let jitter = || random(2001) as f32 / 100. - 10.;
    let delta = rear(v.yaw + jitter(), v.pitch - jitter(), 5.);
    let end = add(eye, delta);
    // The host raycast returns the blocking cell, not the exact intersection.
    // Clip the spray to the entry plane of that cell before inflating the hit box.
    let Some((block, _)) = world.raycast(eye, end, Some(mob.id())) else {
        return;
    };
    let end = block.map_or(end, |p| {
        super::skunk_spray::deposit(world, p, eye, delta);
        let min = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
        let t = (0..3)
            .filter(|&i| delta[i].abs() > 1e-9)
            .map(|i| (min[i] + if delta[i] < 0. { 1. } else { 0. } - eye[i]) / delta[i])
            .fold(0_f64, f64::max)
            .clamp(0., 1.);
        add(eye, delta.map(|d| d * t))
    });
    let (min, max) = spray_bounds(eye, end);
    let active = fx.active_effects(mob).unwrap_or_default();
    for id in es.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        es.with_entity(world, id, |target| {
            if m.kind(target) == Some(KIND)
                || target.flags() & entities::ENTITY_ALIVE == 0
                || target
                    .view()
                    .is_none_or(|v| v.kind & abi::ENTITY_LIVING == 0)
            {
                return;
            }
            target.add_effect("minecraft:nausea", 300, 0, false, true);
            if m.game_mode(target).is_some() {
                m.fire_criterion_trigger(target, SPRAYED, "{}");
            }
            for (_, effect) in &active {
                if let Some(i) = fx.effect_instance(mob, effect) {
                    fx.add_effect_with_flags(
                        target,
                        effect,
                        i.duration,
                        i.amplifier,
                        i.ambient,
                        i.show_particles,
                        i.show_icon,
                    );
                }
            }
        });
    }
    // The advancement trigger and original lingering effect cloud need host support.
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(m), Some(v)) = (mob_ai::require(), mobs::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::FOLLOW_PARENT, 5, 1., ""),
            (native::LOOK_AT_ENTITY, 6, 6., "minecraft:player"),
            (native::LOOK_AROUND, 7, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    if let Some((id, _)) = ai.last_hurt_by(mob)
        && let Some(at) = position(world, id)
    {
        s.spray_at = Some(at);
    }
    if s.remaining > 0 {
        let at = s
            .spray_at
            .unwrap_or_else(|| add(v.position, rear(v.yaw, 0., 1.)));
        let yaw = spray_yaw(v.position, at);
        let next = wrap(yaw + wrap(v.yaw + 10. - yaw).clamp(-15., 15.));
        mob.change(&abi::EntityChange {
            mask: abi::SET_YAW | abi::SET_BODY_YAW,
            yaw: next,
            body_yaw: v.yaw,
            ..Default::default()
        });
    }
    let ready = s.harassment > 200 && s.cooldown == 0;
    if s.advance(
        m.age(mob).is_some_and(|age| age >= 0),
        if ready { random(200) } else { 0 },
        if ready { random(60) } else { 0 },
    ) && let Ok(fx) = effects::require()
    {
        fx.play_sound(
            world,
            v.position,
            "alexsmobs:skunk_spray",
            abi::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(world, mob, if s.progress > 0 { "spray" } else { "" }, "");
    }
    s.save(mob);
}

pub fn owns(key: u64) -> bool {
    matches!(key, SPRAY | PANIC | TEMPT | AVOID | WANDER)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == SPRAY {
            s.actual = 0;
        }
        if key == TEMPT {
            s.tempt_delay = 100;
        }
        if matches!(key, PANIC | AVOID) {
            s.fleeing = None;
            s.threat = None;
        }
        s.save(mob);
        return false;
    }
    if key == SPRAY {
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => s.remaining > 0,
            goal_phase::TICK => {
                ai.stop(mob);
                if s.progress >= 5
                    && let Ok(fx) = effects::require()
                {
                    fx.particles(
                        world,
                        "minecraft:spore_blossom_air",
                        add(add(v.position, rear(v.yaw, v.pitch, 0.4)), [0., 0.4, 0.]),
                        [0.1; 3],
                        0.1,
                        3,
                    );
                }
                if s.spray_pulse(random(2)) {
                    spray(world, mob, v);
                }
                s.save(mob);
                false
            }
            _ => false,
        };
    }
    if s.remaining > 0 {
        return false;
    }
    if key == WANDER {
        return match phase {
            goal_phase::CAN_START => random(60) == 0,
            goal_phase::CONTINUE => ai.navigating(mob),
            goal_phase::START => {
                for _ in 0..10 {
                    let at = add(
                        v.position,
                        [
                            random(21) as f64 - 10.,
                            random(15) as f64 - 7.,
                            random(21) as f64 - 10.,
                        ],
                    );
                    if ai.walk_to(mob, at, 1.) {
                        break;
                    }
                }
                false
            }
            _ => false,
        };
    }
    if key == TEMPT {
        if phase == goal_phase::CAN_START && !s.can_tempt() {
            s.save(mob);
            return false;
        }
        let Some((_, at)) = tempting(world, mob) else {
            return false;
        };
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => true,
            goal_phase::START | goal_phase::TICK => {
                ai.look_at(mob, at);
                if items::distance(v.position, at) < 2.5 {
                    ai.stop(mob);
                } else {
                    ai.walk_to(mob, at, 1.1);
                }
                false
            }
            _ => false,
        };
    }
    if !matches!(key, PANIC | AVOID) {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            let selected = if key == PANIC {
                ai.last_hurt_by(mob)
                    .filter(|(_, stamp)| Some(*stamp) != s.panic_stamp)
                    .and_then(|(id, stamp)| position(world, id).map(|at| (id, at, Some(stamp))))
            } else {
                feared(world, mob).map(|(id, at)| (id, at, None))
            };
            let selected = selected.or_else(|| {
                (key == PANIC && super::burning(mob)).then(|| {
                    let offset = [random(11) as f64 - 5., 0., random(11) as f64 - 5.];
                    (-1, add(v.position, offset), None)
                })
            });
            let Some((id, at, stamp)) = selected else {
                return false;
            };
            let dest = flee_destination(v.position, at);
            s.threat = (id >= 0).then_some(id);
            s.fleeing = Some(dest);
            if key == PANIC {
                s.panic_stamp = stamp;
            }
            s.save(mob);
            true
        }
        goal_phase::CONTINUE => s.fleeing.is_some() && ai.navigating(mob),
        goal_phase::START | goal_phase::TICK => {
            if let Some(dest) = s.fleeing {
                let at = s.threat.and_then(|id| position(world, id));
                let speed = if key == PANIC {
                    1.5
                } else {
                    avoid_speed(at.map(|p| items::distance(v.position, p)))
                };
                if phase == goal_phase::START {
                    ai.walk_to(mob, dest, speed);
                }
                if phase == goal_phase::TICK {
                    if key == AVOID {
                        ai.walk_to(mob, dest, speed);
                    }
                    s.flee_tick(key, at);
                    s.save(mob);
                }
            }
            false
        }
        _ => false,
    }
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/skunk");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    c.require_extension(WorldExtension::Raycast)?;
    c.require_extension(WorldExtension::FaceSturdy)?;
    moddedmc_api::loaded_volume::require_cell_replace()?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    mobs::require_presentation()?;
    mobs::require_loot()?.require_select_default()?;
    mob_ai::require_goal_control()?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::Combat)?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_active_effects()?;
    fx.require_effect_flags()?;
    tags::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.register_criterion_trigger(reg, SPRAYED)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:sheep",
            attributes: &[
                ("minecraft:max_health", 8.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.85, 0.65, 0.65 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 7,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::OnGround,
            carrier_rules: true,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (SPRAY, 1, goal_control::MOVE | goal_control::LOOK),
        (PANIC, 1, goal_control::MOVE),
        (TEMPT, 3, goal_control::MOVE | goal_control::LOOK),
        (AVOID, 3, goal_control::MOVE),
        (WANDER, 4, goal_control::MOVE),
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
    m.add_breeding_goal(reg, KIND, 2, 1.)?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:skunk_idle",
        "alexsmobs:skunk_hurt",
        "alexsmobs:skunk_hurt",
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
    fn temptation_waits_for_one_hundred_admission_checks() {
        let mut s = State {
            tempt_delay: 100,
            ..Default::default()
        };
        for _ in 0..100 {
            assert!(!s.can_tempt());
        }
        assert!(s.can_tempt());
    }
    #[test]
    fn avoidance_uses_release_far_and_near_speeds() {
        assert!((avoid_speed(Some(6.99)) - 1.1).abs() < 1e-9);
        assert!((avoid_speed(Some(7.)) - 1.3).abs() < 1e-9);
        assert!((avoid_speed(Some(9.)) - 1.3).abs() < 1e-9);
        assert!((avoid_speed(None) - 1.3).abs() < 1e-9);
    }
    #[test]
    fn only_active_avoidance_updates_the_spray_target() {
        // EntitySkunk.java:74–79, 94–100, 173–176.
        let mut s = State {
            spray_at: Some([1., 0., 0.]),
            ..Default::default()
        };
        s.flee_tick(PANIC, Some([2., 0., 0.]));
        assert_eq!(s.spray_at, Some([1., 0., 0.]));
        assert_eq!(s.harassment, 10);
        s.flee_tick(AVOID, Some([3., 0., 0.]));
        s.flee_tick(AVOID, None);
        assert_eq!(s.spray_at, Some([3., 0., 0.]));
        assert_eq!(s.harassment, 18);
    }
    #[test]
    fn release_food_fears_and_empty_loot() {
        let read = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        let food = read(include_str!(
            "../resources/data/alexsmobs/tags/item/skunk_breedables.json"
        ));
        let fears = read(include_str!(
            "../resources/data/alexsmobs/tags/entity_type/skunk_fears.json"
        ));
        let loot = read(include_str!(
            "../resources/data/alexsmobs/loot_table/entities/skunk.json"
        ));
        assert_eq!(
            food["values"],
            serde_json::json!(["minecraft:sweet_berries"])
        );
        assert_eq!(
            fears["values"],
            serde_json::json!([
                "minecraft:player",
                "alexsmobs:grizzly_bear",
                "minecraft:polar_bear"
            ])
        );
        assert_eq!(loot["pools"], serde_json::json!([]));
    }
    #[test]
    fn harassment_and_adult_threshold() {
        let mut s = State::default();
        for _ in 0..50 {
            s.harass(4);
            s.advance(true, 0, 0);
        }
        assert_eq!(s.harassment, 150);
        s.harassment = 200;
        s.advance(true, 0, 0);
        assert_eq!(s.remaining, 0);
        s.harass(10);
        s.advance(false, 0, 0);
        assert_eq!(s.remaining, 0);
        s.advance(true, 199, 59);
        assert_eq!((s.harassment, s.cooldown, s.remaining), (0, 398, 119));
    }
    #[test]
    fn spray_progress_and_cadence() {
        let mut s = State {
            remaining: 60,
            ..Default::default()
        };
        for _ in 0..5 {
            assert!(!s.spray_pulse(0));
            s.advance(true, 0, 0);
        }
        assert_eq!(s.progress, 5);
        for _ in 0..11 {
            assert!(!s.spray_pulse(0));
        }
        assert!(!s.spray_pulse(1));
        assert!(s.spray_pulse(0));
        s.remaining = 7;
        assert!(s.advance(true, 0, 0));
        s.remaining = 1;
        assert!(!s.advance(true, 0, 0));
        assert_eq!(s.progress, 4);
    }
    #[test]
    fn rear_faces_threat_and_bounds_include_height() {
        let at = [0., 0., 0.];
        for target in [[0., 0., 5.], [5., 0., 0.], [-5., 0., 0.], [0., 0., -5.]] {
            assert!(items::distance(rear(spray_yaw(at, target), 0., 5.), target) < 1e-6);
        }
        assert_eq!(
            spray_bounds(at, [0., 0., -5.]),
            ([-1., -1., -6.], [1., 2.5, 1.])
        );
    }
}
