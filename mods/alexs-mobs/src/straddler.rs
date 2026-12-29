//! Straddler and its launched stradpole from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:straddler";
pub const SHOOT: u64 = 63071;
const BIOMES: &str = "minecraft:basalt_deltas|biomesoplenty:withered_abyss|incendium:volcanic_deltas|incendium:withered_forest";
const SPEED: f64 = 0.3_f32 as f64;
const SPEED_ATTRIBUTE: &str = "minecraft:movement_speed";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct State {
    launch: Option<u8>,
    see: i32,
    strafe: i32,
    clockwise: bool,
    backwards: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            launch: None,
            see: 0,
            strafe: -1,
            clockwise: false,
            backwards: false,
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
    fn observe(&mut self, visible: bool, distance: f64) {
        if visible != (self.see > 0) {
            self.see = 0;
        }
        self.see += if visible { 1 } else { -1 };
        if distance <= 256. && self.see >= 20 {
            self.strafe += 1;
        } else {
            self.strafe = -1;
        }
        if self.strafe >= 20 {
            if random(10) < 3 {
                self.clockwise = !self.clockwise;
            }
            if random(10) < 3 {
                self.backwards = !self.backwards;
            }
            self.strafe = 0;
        }
        if self.strafe >= 0 {
            if distance > 192. {
                self.backwards = false;
            } else if distance < 64. {
                self.backwards = true;
            }
        }
        if visible && self.launch.is_none() {
            self.launch = Some(0);
        }
    }
    fn advance(&mut self) -> Option<u8> {
        let tick = self.launch?;
        self.launch = (tick < 29).then_some(tick + 1);
        Some(tick)
    }
    fn stop_shooting(&mut self) {
        // StraddlerAIShoot.stop resets sight time, not the strafe or launch.
        self.see = 0;
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}
fn lava(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| f == "minecraft:lava" || f == "minecraft:flowing_lava")
}
fn eye(mob: Entity<'_>) -> Option<[f64; 3]> {
    let mut p = mob.view()?.position;
    p[1] += mob.eye_height().unwrap_or(2.55);
    Some(p)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    world.read(
        &[Pos {
            y: check.position.y - 1,
            ..check.position
        }],
        &mut state,
    ) && c.describe_state(state[0]).is_some_and(|s| {
        t.contains(
            "block",
            "minecraft:base_stone_nether",
            s.split('[').next().unwrap_or(&s),
        )
    })
}
pub fn hurt_allowed(_: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:in_fire" | "minecraft:on_fire" | "minecraft:lava" | "minecraft:hot_floor"
    ) && !(damage == "minecraft:fall" && mob.water_contact().is_some_and(|(_, _, hot)| hot))
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/straddler");
    }
}
fn body_lava(contact: Option<(bool, bool, bool)>, fallback: impl FnOnce() -> bool) -> bool {
    contact.map_or_else(fallback, |(_, _, lava)| lava)
}

fn travel_speed(speed: f32, launch: bool, in_lava: bool) -> f32 {
    speed * if launch { 0.5 } else { 1. } * if in_lava { 0.2 } else { 1. }
}

pub(super) fn travel(mob: Entity<'_>, input: [f64; 3]) -> bool {
    let (Some((water, _, lava)), Ok(steering), Ok(lifecycle)) = (
        mob.water_contact(),
        mob_ai::require_steering(),
        mobs::require_lifecycle(),
    ) else {
        return false;
    };
    if lifecycle.no_ai(mob) != Some(false) {
        return false;
    }
    // EntityStraddler.travel scales this movement step only, not the shared
    // movement_speed attribute. The normal carrier still handles dry ground.
    let speed = travel_speed(
        mob.attribute_value(SPEED_ATTRIBUTE).unwrap_or(SPEED) as f32,
        State::load(mob).launch.is_some(),
        lava,
    );
    steering.set_speed(mob, speed)
        && (water || lava)
        && super::release_motion::swim_in_fluid(mob, input, false, [0.9; 3], -0.005)
}

fn float_motion(mut motion: [f64; 3], depth: f64, covered: bool) -> ([f64; 3], bool) {
    if depth > 0. && depth <= 0.5 {
        motion[1] = motion[1].max(0.);
        (motion, true)
    } else if !covered {
        // The stable liquid shape below blockPosition() ends below the
        // creature's feet. Only lava above can still disqualify this surface.
        (motion, true)
    } else {
        ([0., (depth - 0.5).min(1.) * f64::from(0.2_f32), 0.], false)
    }
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::REVENGE, 1, 1., ""),
            (native_goal_kind::ACTIVE_TARGET, 2, 1., "minecraft:player"),
            (native_goal_kind::ACTIVE_TARGET, 3, 1., "minecraft:villager"),
            (
                native_goal_kind::ACTIVE_TARGET,
                3,
                1.,
                "minecraft:wandering_trader",
            ),
            (native_goal_kind::WANDER, 7, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 8, 8., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 8, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 9, 8., "minecraft:strider"),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    if body_lava(mob.water_contact(), || lava(world, pos(v.position)))
        && let Some([_, depth]) = mob.fluid_depths()
    {
        let covered = lava(world, pos(v.position).offset(0, 1, 0));
        let (motion, on_ground) = float_motion(v.motion, depth, covered);
        mob.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_ON_GROUND,
            motion,
            on_ground,
            ..Default::default()
        });
    }
    let target = ai.target(mob);
    if let Ok(presentation) = mobs::require_presentation() {
        let pose = if s.launch.is_some() { "launch" } else { "" };
        presentation.set(world, mob, pose, "");
    }
    if let Some(tick) = s.advance() {
        if tick == 2 {
            sound(world, mob, "minecraft:item.crossbow.loading_middle");
        }
        if tick == 20
            && let Some(id) = target
        {
            fire(world, mob, id);
        }
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    key == SHOOT
}
pub fn goal(phase: u32, _: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::START {
        ai.set_aggressive(mob, true);
        return true;
    }
    if phase == goal_phase::STOP {
        ai.set_aggressive(mob, false);
        s.stop_shooting();
        s.save(mob);
        ai.stop(mob);
        return false;
    }
    let target = ai.target(mob);
    if phase != goal_phase::TICK {
        return target.is_some() || (phase == goal_phase::CONTINUE && ai.navigating(mob));
    }
    let Some((at, eyes)) = target.and_then(|id| {
        es.with_entity(world, id, |e| Some((e.view()?.position, eye(e)?)))
            .flatten()
    }) else {
        return false;
    };
    let visible = target.is_some_and(|id| {
        mob_ai::require_goal_control().is_ok_and(|g| {
            g.target_predicates(mob, id) & mob_ai::native_target_predicate::LINE_OF_SIGHT != 0
        })
    });
    let delta: [f64; 3] = std::array::from_fn(|i| at[i] - v.position[i]);
    s.observe(visible, delta.iter().map(|d| d * d).sum());
    ai.look_at(mob, eyes);
    if s.strafe < 0 {
        ai.walk_to(mob, at, 0.5);
    } else {
        ai.stop(mob);
        ai.strafe(
            mob,
            if s.backwards { -0.5 } else { 0.5 },
            if s.clockwise { 0.5 } else { -0.5 },
        );
    }
    s.save(mob);
    true
}
fn sound(world: World<'_>, mob: Entity<'_>, id: &str) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(
            world,
            v.position,
            id,
            5,
            2.,
            1. / (random(10000) as f32 / 10000. * 0.4 + 0.8),
        );
    }
}
fn aim(from: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let mut d: [f64; 3] = std::array::from_fn(|i| target[i] - from[i]);
    d[1] -= 1.1_f32 as f64;
    d[1] += ((d.iter().map(|x| x * x).sum::<f64>() as f32).sqrt() * 0.2) as f64;
    let len = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    if len > 1e-9 {
        d.map(|x| x / len * 2.)
    } else {
        [0.; 3]
    }
}
fn fire(world: World<'_>, mob: Entity<'_>, target: i32) {
    let (Ok(es), Some(from), Some(v)) = (entities::require(), eye(mob), mob.view()) else {
        return;
    };
    let Some(to) = es.with_entity(world, target, eye).flatten() else {
        return;
    };
    let velocity = aim(from, to);
    if !super::stradpole::launch(world, mob, from, velocity) {
        return;
    }
    sound(world, mob, "minecraft:item.crossbow.loading_end");
    if let Ok(fx) = effects::require() {
        fx.emit_game_event(
            world,
            "minecraft:projectile_shoot",
            v.position,
            Some(mob.id()),
        );
    }
}
// EntityStradpole.java:326–331 uses the projectile's displacement from its
// parent, even after a ricochet, rather than the victim's position.
fn projectile_knockback_direction(parent: [f64; 3], projectile: [f64; 3]) -> [f64; 2] {
    let dx = projectile[0] - parent[0];
    let dz = projectile[2] - parent[2];
    let len = dx.hypot(dz).max(0.001);
    [dx / len, dz / len]
}

pub(super) fn knockback(target: Entity<'_>, parent: [f64; 3], projectile: [f64; 3]) {
    let Some(v) = target.view() else { return };
    let [dx, dz] = projectile_knockback_direction(parent, projectile);
    let p = 0.7
        * (1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.)
                .clamp(0., 1.));
    if p > 0. {
        target.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                v.motion[0] * 0.5 + dx * p,
                if v.on_ground {
                    (v.motion[1] * 0.5 + p).min(0.4)
                } else {
                    v.motion[1]
                },
                v.motion[2] * 0.5 + dz * p,
            ],
            ..Default::default()
        });
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_presentation()?;
    mobs::require_physics()?;
    mob_ai::require_steering()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    entities::require()?.require_extension(entities::EntitiesExtension::FluidDepths)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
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
            carrier: "minecraft:strider",
            attributes: &[
                ("minecraft:max_health", 28.),
                ("minecraft:knockback_resistance", 0.8),
                ("minecraft:armor", 5.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", SPEED),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.65, 3., 3. * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 70,
            min_count: 1,
            max_count: 3,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: SHOOT,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
        },
    )?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:straddler_idle",
        "alexsmobs:straddler_hurt",
        "alexsmobs:straddler_hurt",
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
    fn surface_contact_preserves_sideways_speed_and_limits_only_downward_motion() {
        let velocity = [0.4, -0.1, -0.25];
        assert_eq!(float_motion(velocity, 0.5, false), ([0.4, 0., -0.25], true));
        assert_eq!(float_motion(velocity, 0.8, false), (velocity, true));
        let rising = [0.4, 0.2, -0.25];
        assert_eq!(float_motion(rising, 0.2, false), (rising, true));
        let (lift, grounded) = float_motion(velocity, 2., true);
        assert!(!grounded);
        assert_eq!(lift, [0., f64::from(0.2_f32), 0.]);
    }

    #[test]
    fn launching_and_lava_scale_only_the_current_movement_step() {
        assert_eq!(travel_speed(1., false, false), 1.);
        assert_eq!(travel_speed(1., true, false), 0.5);
        assert_eq!(travel_speed(1., false, true), 0.2);
        assert_eq!(travel_speed(1., true, true), 0.1);
        assert_eq!(travel_speed(1., false, false), 1.);
    }
}

#[cfg(test)]
mod body_lava_tests {
    use super::body_lava;
    use std::cell::Cell;

    #[test]
    fn known_body_lava_skips_the_block_fallback() {
        assert!(body_lava(Some((false, false, true)), || {
            panic!("known lava must not use the fallback")
        }));
        assert!(!body_lava(Some((true, true, false)), || {
            panic!("water and eyes must not replace the lava flag")
        }));
        assert!(!body_lava(Some((false, false, false)), || {
            panic!("known dry contact must not use the fallback")
        }));
    }

    #[test]
    fn unavailable_contact_uses_the_block_fallback() {
        for in_lava in [false, true] {
            let reads = Cell::new(0);
            assert_eq!(
                body_lava(None, || {
                    reads.set(reads.get() + 1);
                    in_lava
                }),
                in_lava
            );
            assert_eq!(reads.get(), 1);
        }
    }
}
