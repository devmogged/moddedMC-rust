//! The released Forsaken's grounded melee and sonic charge windows.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, EntityChange, EntityView, MobNavigator,
        SET_MOTION, native_target_predicate,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control},
    mobs, tags,
};

pub(crate) const ID: &str = "alexscaves:forsaken";
const SONIC: &str = "alexscaves:forsaken_sonic_boom";
const WEAK: &str = "alexscaves:weak_to_forsaken_sonic_attack";
const IGNORED: &str = "alexscaves:forsaken_ignores";
const CHARGE: &str = "alexscaves:forsaken_sonic_charge";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    entities.require_extension(EntitiesExtension::Data)?;
    entities.require_extension(EntitiesExtension::WorldRandom)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::RuntimeNavigator)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_goals()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_timed_goals()?;
    mobs::require_health()?;
    content.require_extension(WorldExtension::RawBrightness)?;
    content.require_extension(WorldExtension::SkyLight)?;
    tags::require()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(registry, ID)?;
    ai.configure_navigator(registry, ID, MobNavigator::Ground)?;
    ai.on_hurt(registry, ID, crate::mob_catalog::before_hurt)?;
    let goals = mob_ai::require_goals().map_err(missing)?;
    goals.add(registry, ID, 0, NativeGoal::Swim)?;
    goals.add(
        registry,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    goals.add(
        registry,
        ID,
        4,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 8.,
        },
    )?;
    goals.add(registry, ID, 4, NativeGoal::LookAround)?;
    mob_ai::require_timed_goals().map_err(missing)?.add_target(
        registry,
        ID,
        2,
        NearestTarget {
            target: "minecraft:player",
            check_interval: 10,
            check_visibility: true,
            check_can_navigate: false,
        },
    )?;
    let stateful = mob_ai::require_stateful_goals().map_err(missing)?;
    stateful.add::<Encounter>(
        registry,
        &Goal {
            kind: ID,
            key: 0x666f_7273_616b_656e,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    stateful.add::<Shadow>(
        registry,
        &Goal {
            kind: ID,
            key: 0x666f_7273_6861_646f,
            priority: 0,
            controls: 0,
        },
    )
}

#[derive(Default)]
struct Shadow {
    remaining: u8,
}

impl Shadow {
    fn sample(&mut self, below_half: bool, light: Option<u8>, age: i32) -> bool {
        if !below_half {
            self.remaining = 0;
        } else {
            self.remaining = match light {
                Some(0..=4) => 30,
                Some(_) => self.remaining.saturating_sub(1),
                None => 0,
            };
        }
        self.remaining != 0 && age % 30 == 0
    }
}

impl StatefulGoal for Shadow {
    fn can_start(&mut self, _: World<'_>, _: Entity<'_>) -> bool {
        true
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(view), Some(age), Ok(health), Ok(mobs)) = (
            mob.view(),
            mob.age(),
            mobs::require_health(),
            mobs::require(),
        ) else {
            return;
        };
        let Some((current, max)) = mobs.health(mob) else {
            return;
        };
        let below_half = current > 0. && current < max * 0.5;
        let light = below_half
            .then(|| {
                let [x, y, z] = view.position.map(|coord| coord.floor() as i32);
                world.raw_brightness(
                    Pos {
                        x,
                        y: y.saturating_add(1),
                        z,
                    },
                    world.sky_darken()?,
                )
            })
            .flatten();
        if self.sample(below_half, light, age) {
            let _ = health.set(mob, (current + 1.0).min(max));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Move {
    Bite,
    Left,
    Right,
    LiftLeft,
    LiftRight,
    Smash,
    Screech,
    Blast,
}

impl Move {
    fn length(self) -> u8 {
        match self {
            Self::Bite => 15,
            Self::Left | Self::Right => 33,
            Self::LiftLeft | Self::LiftRight => 48,
            Self::Smash => 30,
            Self::Screech => 35,
            Self::Blast => 45,
        }
    }

    fn sound(self) -> Option<&'static str> {
        match self {
            Self::Bite => Some("alexscaves:forsaken_bite"),
            Self::Screech => Some("alexscaves:forsaken_screech"),
            Self::Blast => Some("alexscaves:forsaken_aoe"),
            _ => None,
        }
    }

    fn melee_pulse(self, at: u8) -> Option<(f32, f64)> {
        match self {
            Self::Bite if (5..=8).contains(&at) => Some((1.0, 1.0)),
            Self::Left | Self::Right if (15..=18).contains(&at) => Some((0.8, 2.0)),
            _ => None,
        }
    }

    fn lifting(self) -> bool {
        matches!(self, Self::LiftLeft | Self::LiftRight)
    }

    fn held_offset(self, at: u8) -> [f64; 3] {
        let side = if self == Self::LiftLeft { 1.0 } else { -1.0 };
        match at {
            ..=10 => [0., 0., 4.],
            11..=15 => [0., 1., f64::from(3.7_f32)],
            16..=25 => [side * 2.75, f64::from(4.65_f32), f64::from(1.9_f32)],
            _ => [
                side * f64::from(1.2_f32),
                f64::from(3.15_f32),
                f64::from(2.4_f32),
            ],
        }
    }
}

#[derive(Default)]
struct Encounter {
    active: Option<(Move, u8)>,
    pending_screech: Option<(i32, u32)>,
    charged: bool,
    held: Option<i32>,
}

fn melee(roll: i32, left: bool, height: f64) -> Move {
    match (roll, height < 2., left) {
        (0, true, true) => Move::LiftLeft,
        (0, true, false) => Move::LiftRight,
        (0..=1, _, true) => Move::Left,
        (0..=1, _, false) => Move::Right,
        (2, _, _) => Move::Smash,
        _ => Move::Bite,
    }
}

fn target(mob: Entity<'_>) -> Option<i32> {
    let id = mob_ai::require().ok()?.target(mob)?;
    let mask = native_target_predicate::VALID | native_target_predicate::CAN_ATTACK;
    let facts = mob_ai::require_goal_control()
        .ok()?
        .target_predicates(mob, id);
    (facts & mask == mask).then_some(id)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3)
        .map(|axis| (a[axis] - b[axis]).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn sonic_damage(target: Entity<'_>) -> f32 {
    if tags::require().is_ok_and(|tags| {
        tags.contains(
            "entity_type",
            WEAK,
            crate::mob_catalog::logical_entity_id(target),
        )
    }) {
        45.
    } else {
        4.
    }
}

fn can_hit(mob: Entity<'_>, victim: Entity<'_>) -> bool {
    let facts = mob_ai::require_goal_control()
        .ok()
        .map(|control| control.target_predicates(mob, victim.id()));
    facts.is_some_and(|facts| facts & native_target_predicate::CAN_ATTACK != 0)
        && victim.flags() & ENTITY_ALIVE != 0
        && victim
            .view()
            .is_some_and(|view| view.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0)
        && !tags::require().is_ok_and(|tags| {
            tags.contains(
                "entity_type",
                IGNORED,
                crate::mob_catalog::logical_entity_id(victim),
            )
        })
}

fn play(world: World<'_>, mob: Entity<'_>, sound: &str) {
    if let Ok(fx) = effects::require() {
        fx.play_entity_sound(world, mob.id(), sound, SOUND_HOSTILE, 2.5, 1.0);
    }
}

pub(crate) fn before_hurt(mob: Entity<'_>, source: &str) -> bool {
    if source != "minecraft:sonic_boom" {
        return true;
    }
    // A Warden's sonic boom charges this Forsaken instead of harming it.
    mob.set_opaque_data(CHARGE, &[1]);
    false
}

impl StatefulGoal for Encounter {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        target(mob).is_some()
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        *self = Self::default();
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Ok(entities), Ok(ai), Some(own)) = (
            target(mob),
            entities::require(),
            mob_ai::require(),
            mob.view(),
        ) else {
            return;
        };
        let _ = entities.with_entity(world, id, |enemy| {
            let Some(other) = enemy.view() else { return };
            let separation = distance(own.position, other.position);
            let visible = ai.can_see(mob, enemy);
            let width = crate::deep_one_combat::width(mob).unwrap_or(3.0)
                + crate::deep_one_combat::width(enemy).unwrap_or_default();
            let mut aim = other.position;
            aim[1] += enemy.eye_height().unwrap_or_default();
            ai.look_at(mob, aim);
            if let Some((locked, delay)) = self.pending_screech {
                if delay == 1 {
                    self.pending_screech = None;
                    if visible && id == locked {
                        let _ = enemy.hurt_by(mob.id(), SONIC, sonic_damage(enemy));
                        apply_push(enemy, own.body_yaw, 1.0);
                    }
                } else {
                    self.pending_screech = Some((locked, delay - 1));
                }
            }
            if self.active.is_none() {
                if !self.charged
                    && ((separation > 20.0 && world.random_int(100) == Some(0))
                        || (mob.opaque_data(CHARGE).as_deref() == Some(&[1])
                            && mob.set_opaque_data(CHARGE, &[])))
                {
                    self.charged = true;
                }
                let choice = if self.charged && visible && separation < 200.0 {
                    self.charged = false;
                    Some(
                        if separation > 10.0 || world.random_int(5).is_some_and(|roll| roll < 2) {
                            Move::Screech
                        } else {
                            Move::Blast
                        },
                    )
                } else if visible && separation < width + 1.0 {
                    let height = enemy.body().map_or(2., |body| body.max[1] - body.min[1]);
                    world.random_int(4).map(|roll| {
                        let left = roll < 2 && world.random_int(2) == Some(0);
                        melee(roll, left, height)
                    })
                } else {
                    None
                };
                if let Some(chosen) = choice {
                    self.active = Some((chosen, 0));
                    if let Some(sound) = chosen.sound() {
                        play(world, mob, sound);
                    }
                } else {
                    ai.walk_to(mob, other.position, 1.0);
                    return;
                }
            }
            ai.stop(mob);
            let Some((chosen, before)) = self.active else {
                return;
            };
            let at = before + 1;
            self.active = (at < chosen.length()).then_some((chosen, at));
            let eligible = visible && can_hit(mob, enemy);
            if chosen.lifting() && eligible && separation < 10. {
                if self.held != Some(id) {
                    play(world, mob, "alexscaves:forsaken_grab");
                    self.held = Some(id);
                }
                if (10..=38).contains(&at) {
                    carry(enemy, own, chosen.held_offset(at), other.position);
                }
                if at >= 30 && separation < width + 5. {
                    let _ = self.use_melee(world, mob, enemy, 1.2);
                }
            } else {
                self.held = None;
            }
            if let Some((scale, extra)) = chosen.melee_pulse(at) {
                let hit = eligible
                    && separation < width + extra
                    && self.use_melee(world, mob, enemy, scale);
                if matches!(chosen, Move::Left | Move::Right) {
                    let angle = if matches!(chosen, Move::Left) {
                        90.
                    } else {
                        -90.
                    };
                    // Failed bites don't shove, but both swipes have the original weak push.
                    apply_push(enemy, own.body_yaw + angle, if hit { 3. } else { 0.5 });
                    if hit {
                        play(world, mob, "alexscaves:forsaken_grab");
                    }
                }
            }
            if matches!(chosen, Move::Smash) && (10..=15).contains(&at) {
                smash(world, ai, mob, own.position, own.body_yaw);
            }
            if matches!(chosen, Move::Screech)
                && (10..=30).contains(&at)
                && self.pending_screech.is_none()
            {
                self.pending_screech =
                    Some((id, (separation * f64::from(0.2_f32)).ceil().max(1.) as u32));
            }
            if matches!(chosen, Move::Blast) && (10..=30).contains(&at) && at % 5 == 0 {
                blast(
                    world,
                    mob,
                    own.position,
                    (sonic_damage(enemy) * 0.65).ceil(),
                );
            }
        });
    }
}

impl Encounter {
    fn use_melee(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        victim: Entity<'_>,
        scale: f32,
    ) -> bool {
        let hit = melee_damage(mob, victim, scale);
        if !self.charged && world.random_int(5) == Some(0) {
            self.charged = true;
        }
        hit
    }
}

fn melee_damage(mob: Entity<'_>, victim: Entity<'_>, scale: f32) -> bool {
    mob.attribute_value("minecraft:attack_damage")
        .is_some_and(|attack| {
            victim.hurt_by(mob.id(), "minecraft:mob_attack", attack as f32 * scale) == Some(true)
        })
}

fn carry(victim: Entity<'_>, carrier: EntityView, [x, y, z]: [f64; 3], from: [f64; 3]) {
    let (sin, cos) = f64::from(carrier.body_yaw).to_radians().sin_cos();
    let at = [
        carrier.position[0] + x * cos - z * sin,
        carrier.position[1] + y,
        carrier.position[2] + x * sin + z * cos,
    ];
    victim.reset_fall_distance();
    let _ = victim.change(&EntityChange {
        mask: SET_MOTION,
        motion: std::array::from_fn(|i| (at[i] - from[i]) * f64::from(0.33_f32)),
        ..Default::default()
    });
}

fn blast(world: World<'_>, mob: Entity<'_>, at: [f64; 3], amount: f32) {
    let Ok(entities) = entities::require() else {
        return;
    };
    let min = [at[0] - 16., at[1] - 8., at[2] - 16.];
    let max = [at[0] + 16., at[1] + 8., at[2] + 16.];
    for id in entities.entities_in(world, min, max, mob.id()) {
        let _ = entities.with_entity(world, id, |victim| {
            if !can_hit(mob, victim)
                || !victim
                    .view()
                    .is_some_and(|view| distance(view.position, at) <= 14.)
            {
                return;
            }
            let _ = victim.hurt_by(mob.id(), SONIC, amount);
        });
    }
}

fn apply_push(victim: Entity<'_>, yaw: f32, force: f64) {
    let Some(view) = victim.view() else { return };
    let resist = victim
        .attribute_value("minecraft:knockback_resistance")
        .unwrap_or_default();
    let force = force * (1. - resist);
    if force <= 0. {
        return;
    }
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let [x, y, z] = view.motion;
    let motion = [
        x * 0.5 - sin * force,
        if view.on_ground {
            (y * 0.5 + force).min(0.4)
        } else {
            y
        },
        z * 0.5 + cos * force,
    ];
    let _ = victim.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn smash(world: World<'_>, ai: mob_ai::MobAi, mob: Entity<'_>, at: [f64; 3], heading: f32) {
    let (Ok(entities), Some(attack)) = (
        entities::require(),
        mob.attribute_value("minecraft:attack_damage"),
    ) else {
        return;
    };
    let (sin, cos) = f64::from(heading).to_radians().sin_cos();
    let front = [at[0] - 3.5 * sin, at[1], at[2] + 3.5 * cos];
    let min = [front[0] - 4., front[1] - 2., front[2] - 4.];
    let max = [front[0] + 4., front[1] + 3., front[2] + 4.];
    let own_width = crate::deep_one_combat::width(mob).unwrap_or(3.0);
    let mut struck = false;
    for id in entities.entities_in(world, min, max, mob.id()) {
        let _ = entities.with_entity(world, id, |victim| {
            let Some(view) = victim.view() else { return };
            if !can_hit(mob, victim)
                || !ai.can_see(mob, victim)
                || distance(view.position, front) > 4.
                || distance(view.position, at)
                    >= own_width + crate::deep_one_combat::width(victim).unwrap_or_default() + 3.
                || victim.hurt_by(
                    mob.id(),
                    "minecraft:mob_attack",
                    (attack * f64::from(0.8_f32)) as f32,
                ) != Some(true)
            {
                return;
            }
            struck = true;
            if view.on_ground {
                let mut motion = view.motion;
                motion[1] += 0.5;
                let _ = victim.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        });
    }
    if struck {
        play(world, mob, "alexscaves:forsaken_grab");
    }
}

#[cfg(test)]
#[test]
fn original_bite_slash_and_sonic_animation_windows() {
    assert_eq!(Move::Bite.length(), 15);
    assert!(Move::Bite.melee_pulse(4).is_none());
    assert_eq!(Move::Bite.melee_pulse(5), Some((1., 1.)));
    assert!(Move::Bite.melee_pulse(9).is_none());
    for slash in [Move::Left, Move::Right] {
        assert_eq!(slash.length(), 33);
        assert!(slash.melee_pulse(14).is_none());
        assert_eq!(slash.melee_pulse(18), Some((0.8, 2.0)));
        assert!(slash.melee_pulse(19).is_none());
    }
    assert_eq!(Move::Screech.length(), 35);
    assert_eq!(Move::Blast.length(), 45);
    assert_eq!(melee(0, true, 1.8), Move::LiftLeft);
    assert_eq!(melee(0, false, 2.), Move::Right);
    assert_eq!(Move::LiftRight.length(), 48);
    assert_eq!(Move::LiftLeft.held_offset(20)[0], 2.75);
    assert_eq!(Move::LiftRight.held_offset(20)[0], -2.75);
}

#[cfg(test)]
#[test]
fn shadow_uses_strict_half_health_threshold_and_30_tick_decay() {
    let mut shadow = Shadow::default();
    assert!(!shadow.sample(false, Some(0), 30));
    assert!(!shadow.sample(true, Some(5), 60));
    assert!(!shadow.sample(true, Some(4), 61));
    assert!(shadow.sample(true, Some(4), 90));
    for age in 91..120 {
        assert!(!shadow.sample(true, Some(5), age));
    }
    assert!(!shadow.sample(true, Some(5), 120));
    assert!(!shadow.sample(true, Some(4), 151));
    assert!(!shadow.sample(true, None, 180));
    assert!(shadow.sample(true, Some(4), 210));
    assert!(!shadow.sample(false, Some(0), 240));
}
