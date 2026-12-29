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
const TRAVEL_MODIFIER: &str = "alexsmobs:straddler_travel";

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
pub fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:in_fire" | "minecraft:on_fire" | "minecraft:lava" | "minecraft:hot_floor"
    ) && !(damage == "minecraft:fall" && mob.view().is_some_and(|v| lava(world, pos(v.position))))
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/straddler");
    }
}
fn speed_lava_contact(
    contact: Option<(bool, bool, bool)>,
    fallback: impl FnOnce() -> bool,
) -> bool {
    contact.map_or_else(fallback, |(_, _, lava)| lava)
}

fn travel_modifier(launch: bool, in_lava: bool) -> Option<f64> {
    let factor = if launch { 0.5 } else { 1. } * if in_lava { 0.2_f32 as f64 } else { 1. };
    (launch || in_lava).then_some(factor - 1.)
}
fn float_motion(mut motion: [f64; 3], depth: f64) -> ([f64; 3], bool) {
    if depth > 0. && depth <= 0.5 {
        motion[1] = motion[1].max(0.);
        (motion, true)
    } else {
        (
            [0., (depth - 0.5).clamp(0., 1.) * 0.2_f32 as f64, 0.],
            false,
        )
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
    let p = pos(v.position);
    let in_lava = lava(world, p);
    if let Ok(modifiers) = mobs::require_attribute_modifiers() {
        let speed_in_lava = speed_lava_contact(mob.water_contact(), || in_lava);
        if let Some(amount) = travel_modifier(s.launch.is_some(), speed_in_lava) {
            modifiers.set(
                mob,
                SPEED_ATTRIBUTE,
                TRAVEL_MODIFIER,
                amount,
                mobs::AttributeOperation::AddMultipliedTotal,
                false,
            );
        } else {
            modifiers.remove(mob, SPEED_ATTRIBUTE, TRAVEL_MODIFIER);
        }
    }
    if in_lava {
        // shortcut: the host exposes fluid blocks, not the native fluid surface height.
        // Use the top of the contiguous lava column until a fluid-height query exists.
        let mut top = p.y + 1;
        while top < p.y + 4 && lava(world, Pos { y: top, ..p }) {
            top += 1;
        }
        let (motion, on_ground) = float_motion(v.motion, top as f64 - v.position[1]);
        mob.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_ON_GROUND,
            motion,
            on_ground,
            ..Default::default()
        });
    }
    let target = ai.target(mob);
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
    if phase == goal_phase::STOP {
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
    let visible = eye(mob)
        .and_then(|from| world.raycast(from, eyes, Some(mob.id())))
        .is_some_and(|(block, _)| block.is_none());
    let delta: [f64; 3] = std::array::from_fn(|i| at[i] - v.position[i]);
    s.observe(visible, delta.iter().map(|d| d * d).sum());
    ai.look_at(mob, eyes);
    if s.strafe < 0 {
        ai.walk_to(mob, at, 0.5);
    } else {
        ai.stop(mob);
        let len = delta[0].hypot(delta[2]).max(0.001);
        let f = if s.backwards { -0.5 } else { 0.5 };
        let side = if s.clockwise { 0.5 } else { -0.5 };
        let k = mob.attribute_value(SPEED_ATTRIBUTE).unwrap_or(SPEED);
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                (delta[0] * f - delta[2] * side) / len * k,
                v.motion[1],
                (delta[2] * f + delta[0] * side) / len * k,
            ],
            ..Default::default()
        });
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
    mobs::require_attribute_modifiers()?;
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
            controls: goal_control::MOVE | goal_control::LOOK,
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
mod speed_lava_contact_tests {
    use super::speed_lava_contact;
    use std::cell::Cell;

    #[test]
    fn known_body_lava_selects_speed_factor_without_fallback() {
        assert!(speed_lava_contact(Some((false, false, true)), || {
            panic!("known lava must not use the fallback")
        }));
        assert!(!speed_lava_contact(Some((true, true, false)), || {
            panic!("water and eyes must not replace the lava flag")
        }));
        assert!(!speed_lava_contact(Some((false, false, false)), || {
            panic!("known dry contact must not use the fallback")
        }));
    }

    #[test]
    fn unavailable_contact_preserves_existing_speed_lava_predicate() {
        for in_lava in [false, true] {
            let reads = Cell::new(0);
            assert_eq!(
                speed_lava_contact(None, || {
                    reads.set(reads.get() + 1);
                    in_lava
                }),
                in_lava
            );
            assert_eq!(reads.get(), 1);
        }
    }
}
