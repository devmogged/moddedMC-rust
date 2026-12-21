//! Released Luxtructosaurus encounter phases and grounded attacks (2.0.2).
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_LIVING, EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW,
        SET_MOTION, death_drop_flags, native_target_predicate,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control},
    mobs,
};

pub(crate) const ID: &str = "alexscaves:luxtructosaurus";
const WINDUP: &str = "alexscaves:luxtructosaurus_attack_stomp";
const KICK: &str = "alexscaves:luxtructosaurus_kick";
const STOMP: &str = "alexscaves:luxtructosaurus_stomp";
const SUMMON: &str = "alexscaves:luxtructosaurus_summon";
const DEATH_RELEASE: u8 = 111;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Summon,
    Stomp,
    Kick { left: bool },
    // The release's animated tail endpoint is not a body-centred impact.
    // Keep the original time occupied without pretending it hit something.
    TailWindow,
}

impl Action {
    const fn duration(self) -> i64 {
        match self {
            Self::Summon => 120,
            Self::Stomp => 50,
            Self::Kick { .. } => 20,
            Self::TailWindow => 40,
        }
    }

    const fn impact(self) -> Option<(i64, [f64; 3], f64, f32)> {
        match self {
            Self::Stomp => Some((30, [0.; 3], 10., 1.2)),
            Self::Kick { left } => Some((8, [if left { 2. } else { -2. }, 0., 2.5], 5., 0.8)),
            Self::TailWindow | Self::Summon => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Stomp,
    Kick,
    Tail,
}

fn choose(separation: f64, reach: f64, on_ground: bool, roll: f32) -> Option<Choice> {
    if separation >= reach + 4. {
        None
    } else if f64::from(roll) < 0.33 && on_ground {
        Some(Choice::Stomp)
    } else if f64::from(roll) < 0.66 && separation < reach + 1. {
        Some(Choice::Kick)
    } else {
        Some(Choice::Tail)
    }
}

#[derive(Clone, Copy)]
struct Beat {
    action: Action,
    began: i64,
    last: i64,
}

type Key = (&'static str, [u8; 16]);
static BEATS: Mutex<Option<HashMap<Key, Beat>>> = Mutex::new(None);

fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((world.dimension_id()?, mobs::require().ok()?.uuid(mob)?))
}

fn active(key: Key, now: i64) -> Option<Action> {
    let mut map = BEATS.lock().unwrap_or_else(PoisonError::into_inner);
    let beats = map.as_mut()?;
    beats.retain(|&(dimension, _), beat| {
        dimension != key.0
            || (now.saturating_sub(beat.last) <= 2 && now - beat.began < beat.action.duration())
    });
    beats.get(&key).map(|beat| beat.action)
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    crate::amber_monolith::require(content)?;
    let es = entities::require()?;
    for feature in [
        EntitiesExtension::Movement,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::CombatRandom,
    ] {
        es.require_extension(feature)?;
    }
    let ai = mob_ai::require()?;
    for feature in [MobAiExtension::Combat, MobAiExtension::VanillaGoals] {
        ai.require_extension(feature)?;
    }
    mob_ai::require_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    mobs::require_lifecycle()?;
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    mobs::require_health()?.require_death_animation()?;
    mobs::require_loot()?.require_deferred_death_drops()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ID)?;
    let normal = mob_ai::require_goals().map_err(missing)?;
    normal.add(reg, ID, 0, NativeGoal::Swim)?;
    normal.add(
        reg,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    normal.add(
        reg,
        ID,
        3,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 30.,
        },
    )?;
    normal.add(reg, ID, 4, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(missing)?;
    timed.add_stroll(reg, ID, 2, 1., 10)?;
    timed.add_target(
        reg,
        ID,
        2,
        NearestTarget {
            target: "minecraft:player",
            check_interval: 10,
            check_visibility: false,
            check_can_navigate: false,
        },
    )?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Pursue>(
            reg,
            &Goal {
                kind: ID,
                key: 0x6c75_7873_7472_6b65,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    mobs::require().map_err(missing)?.on_death(reg, ID, death)
}

pub(crate) fn awaken(world: World<'_>, mob: Entity<'_>) {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return;
    };
    BEATS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(
            key,
            Beat {
                action: Action::Summon,
                began: now,
                last: now,
            },
        );
}

fn death(world: World<'_>, mob: Entity<'_>) {
    crate::amber_monolith::boss_defeated(world, mob);
    if let Some(key) = key(world, mob)
        && let Some(beats) = BEATS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        beats.remove(&key);
    }
    if let (Ok(health), Ok(loot)) = (mobs::require_health(), mobs::require_loot())
        && health.set_death_animation_ticks(mob, DEATH_RELEASE)
    {
        // The original holds the rolled boss loot until animationTick > 110.
        // Keep native player attribution, Looting and the real entity loot table.
        loot.defer_death_drops(mob, death_drop_flags::GLOWING, 10, None);
    }
}

#[derive(Default)]
struct Pursue;

fn target(mob: Entity<'_>) -> Option<i32> {
    let ai = mob_ai::require_goal_control().ok()?;
    let other = ai.target(mob)?;
    (ai.target_predicates(mob, other) & native_target_predicate::CAN_ATTACK != 0).then_some(other)
}

impl StatefulGoal for Pursue {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        target(mob).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(own), Some(bbox), Some(now), Some(key), Ok(ai), Ok(entities)) = (
            target(mob),
            mob.view(),
            mob.body(),
            world.game_time(),
            key(world, mob),
            mob_ai::require(),
            entities::require(),
        ) else {
            return;
        };
        let current = active(key, now);
        if current == Some(Action::Summon) {
            ai.stop(mob);
            return;
        }
        entities.with_entity(world, id, |prey| {
            let (Some(view), Some(body)) = (prey.view(), prey.body()) else {
                return;
            };
            if crate::mob_catalog::logical_entity_id(prey) == ID {
                return;
            }
            let offset = difference(view.position, own.position);
            let distance = length_squared(offset).sqrt();
            let reach = bbox.max[0] - bbox.min[0] + body.max[0] - body.min[0];
            if distance > reach {
                ai.walk_to(mob, view.position, 1.);
            }
            if matches!(current, Some(Action::Kick { .. } | Action::TailWindow)) {
                let before = own.body_yaw;
                let facing = -(offset[0].atan2(offset[2]) as f32).to_degrees();
                let yaw = crate::mob_catalog::turn(before, facing, 15.);
                mob.change(&EntityChange {
                    mask: SET_BODY_YAW | SET_HEAD_YAW,
                    body_yaw: yaw,
                    head_yaw: yaw,
                    ..EntityChange::default()
                });
                ai.look_at(mob, view.position);
            }
            if current.is_some() || distance >= reach + 4. {
                return;
            }
            let Some(roll) = mob.combat_random_float() else {
                return;
            };
            let action = match choose(distance, reach, own.on_ground, roll) {
                Some(Choice::Stomp) => {
                    play(world, mob, WINDUP, voice_pitch(mob));
                    Action::Stomp
                }
                Some(Choice::Kick) => {
                    play(world, mob, KICK, voice_pitch(mob));
                    let Some(side) = mob.combat_random_int(2) else {
                        return;
                    };
                    Action::Kick { left: side == 0 }
                }
                Some(Choice::Tail) => {
                    // Still consume the released random side decision.
                    let _ = voice_pitch(mob);
                    let _ = mob.combat_random_int(2);
                    Action::TailWindow
                }
                None => return,
            };
            BEATS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(HashMap::new)
                .insert(
                    key,
                    Beat {
                        action,
                        began: now,
                        last: now,
                    },
                );
        });
    }
}

fn voice_pitch(mob: Entity<'_>) -> f32 {
    let one = mob.combat_random_float().unwrap_or(0.5);
    let two = mob.combat_random_float().unwrap_or(0.5);
    1. + (one - two) * 0.2
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return;
    };
    let (summoning, initial_cue, impact) = {
        let mut map = BEATS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(beats) = map.as_mut() else { return };
        let Some(beat) = beats.get_mut(&key) else {
            return;
        };
        let elapsed = now - beat.began;
        if now.saturating_sub(beat.last) > 2
            || elapsed >= beat.action.duration()
            || mob.flags() & ENTITY_ALIVE == 0
        {
            beats.remove(&key);
            return;
        }
        if beat.last == now {
            return;
        }
        beat.last = now;
        (
            beat.action == Action::Summon,
            beat.action == Action::Summon && elapsed == 6,
            beat.action
                .impact()
                .filter(|(frame, _, _, _)| *frame == elapsed),
        )
    };
    if summoning {
        if initial_cue {
            play(world, mob, SUMMON, 1.);
        }
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
    if let Some((frame, local, radius, scale)) = impact {
        if frame == 30 {
            play(world, mob, STOMP, 1.);
        }
        hit(world, mob, local, radius, scale);
    }
}

fn play(world: World<'_>, mob: Entity<'_>, sound: &str, pitch: f32) {
    if let Ok(sound_api) = effects::require() {
        sound_api.play_entity_sound(world, mob.id(), sound, SOUND_HOSTILE, 3., pitch);
    }
}

fn difference(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn length_squared(delta: [f64; 3]) -> f64 {
    delta.into_iter().map(|value| value * value).sum()
}

fn center(view: EntityView, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let (sin, cos) = (-view.body_yaw.to_radians()).sin_cos();
    let (sin, cos) = (f64::from(sin), f64::from(cos));
    [
        view.position[0] + x * cos + z * sin,
        view.position[1] + y,
        view.position[2] + z * cos - x * sin,
    ]
}

fn hit(world: World<'_>, mob: Entity<'_>, local: [f64; 3], radius: f64, scale: f32) {
    let (Some(view), Some(damage), Ok(native), Ok(entities)) = (
        mob.view(),
        mob.attribute_value("minecraft:attack_damage"),
        mobs::require(),
        entities::require(),
    ) else {
        return;
    };
    let at = center(view, local);
    for id in entities.entities_in(
        world,
        at.map(|a| a - radius),
        at.map(|a| a + radius),
        mob.id(),
    ) {
        entities.with_entity(world, id, |target| {
            let Some(candidate) = target.view() else {
                return;
            };
            if candidate.kind & ENTITY_LIVING == 0
                || target.flags() & ENTITY_ALIVE == 0
                || crate::mob_catalog::logical_entity_id(target) == ID
                || native.allied(target, mob)
                || native.game_mode(target) == Some(3)
                || length_squared(difference(candidate.position, at)) > radius * radius
                || target.hurt_by(mob.id(), "minecraft:mob_attack", damage as f32 * scale)
                    != Some(true)
            {
                return;
            }
            knockback(target, at);
        });
    }
}

fn knockback(target: Entity<'_>, at: [f64; 3]) {
    let Some(view) = target.view() else { return };
    let [x, _, z] = difference(view.position, at);
    let length = x.hypot(z);
    let strength = 2.
        * (1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.));
    if strength <= 0. || length < 1e-4 {
        return;
    }
    target.change(&EntityChange {
        mask: SET_MOTION,
        motion: [
            view.motion[0] * 0.5 + x * strength / length,
            if view.on_ground {
                (view.motion[1] * 0.5 + strength).min(0.4)
            } else {
                view.motion[1]
            },
            view.motion[2] * 0.5 + z * strength / length,
        ],
        ..EntityChange::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_ground_and_width_select_distinct_attack_windows() {
        assert_eq!(choose(9., 6.6, true, 0.32), Some(Choice::Stomp));
        assert_eq!(choose(9., 6.6, false, 0.32), Some(Choice::Tail));
        assert_eq!(choose(7., 6.6, true, 0.4), Some(Choice::Kick));
        assert_eq!(choose(8., 6.6, true, 0.4), Some(Choice::Tail));
        assert_eq!(choose(10.6, 6.6, true, 0.1), None);
    }

    #[test]
    fn stomp_and_side_kicks_use_the_released_physical_frames_and_centres() {
        let origin = EntityView {
            position: [10., 5., 20.],
            ..EntityView::default()
        };
        let (frame, local, radius, damage) = Action::Stomp.impact().unwrap();
        assert_eq!(
            (frame, center(origin, local), radius, damage),
            (30, origin.position, 10., 1.2)
        );
        for (left, x) in [(true, 12.), (false, 8.)] {
            let (frame, local, radius, damage) = Action::Kick { left }.impact().unwrap();
            assert_eq!(
                (frame, center(origin, local), radius, damage),
                (8, [x, 5., 22.5], 5., 0.8)
            );
        }
        assert!(Action::TailWindow.impact().is_none());
    }
}
