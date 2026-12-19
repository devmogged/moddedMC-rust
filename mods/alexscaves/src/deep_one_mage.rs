//! Alex's Caves 2.0.2 Mage cast, strafe, transition and spin selection.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, MobNavigator, SET_BODY_YAW, SET_MOTION, SET_YAW, native_target_predicate},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, ENTITY_NON_LIVING, EntitiesExtension, Entity},
    mob_ai::{self, StatefulGoal},
    mobs, projectile_world,
};

use crate::{abyssal_water_bolt, abyssal_waves, deep_one_combat};

pub(crate) const ID: &str = "alexscaves:deep_one_mage";
const CAST_TICK: u8 = 16;
const CAST_LENGTH: u8 = 25;
const SPIN_LENGTH: u8 = 70;
const BUBBLED: &str = "alexscaves:bubbled";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::ClipColliders)?;
    effects::require()?.require_custom_effects()?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    projectile_world::require_named_actors()?;
    projectile_world::require_actor_contact()?;
    mobs::require_lifecycle()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    deep_one_combat::register_goals_with_navigator::<Attack>(
        reg,
        ID,
        0x6465_6570_2d6d_6167,
        MobNavigator::Flying,
    )?;
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(reg, ID, 0, Some(crate::mob_catalog::tick), None)
}

pub(crate) fn tick_living(_world: World<'_>, mage: Entity<'_>) {
    let (Ok(mobs), Ok(effects), Some(wet)) = (
        mobs::require(),
        effects::require(),
        mage.water_contact().map(|f| f.0),
    ) else {
        return;
    };
    let bubbled = effects.effect_instance(mage, BUBBLED).is_some();
    if wet && bubbled {
        mage.remove_effect(BUBBLED);
    } else if !wet && !bubbled {
        mage.add_effect(BUBBLED, 200, 0, false, true);
    }
    mobs.set_no_gravity(mage, !wet);
}

pub(crate) fn move_control(mage: Entity<'_>, wanted: Option<mobs::MobMoveTarget>) -> bool {
    if mage.water_contact().is_some_and(|f| f.0) {
        return crate::aquatic_goals::vertical_move(mage, wanted, 0.8, 10.);
    }
    let (Some(view), Some(body)) = (mage.view(), mage.body()) else {
        return false;
    };
    let mut motion = view.motion;
    motion[1] += (f64::from(mage.age().unwrap_or_default()) * 0.1).sin() * f64::from(0.005_f32);
    let mut mask = SET_MOTION;
    let mut yaw = view.yaw;
    if let Some(wanted) = wanted {
        let delta: [f64; 3] = std::array::from_fn(|i| wanted.position[i] - view.position[i]);
        let distance = delta[0].hypot(delta[1]).hypot(delta[2]);
        let size = (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.;
        if distance > f64::EPSILON {
            let step = delta.map(|n| n * wanted.speed * 0.025 / distance);
            for i in 0..3 {
                motion[i] += step[i];
            }
            if distance >= size
                && mob_ai::require()
                    .ok()
                    .and_then(|ai| ai.target(mage))
                    .is_none()
            {
                yaw = -(step[0].atan2(step[2]) as f32).to_degrees();
                mask |= SET_YAW | SET_BODY_YAW;
            }
        }
    }
    mage.change(&EntityChange {
        mask,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
    true
}

#[derive(Clone, Copy)]
enum Animation {
    Cast,
    Spin,
}

impl Animation {
    fn length(self) -> u8 {
        match self {
            Self::Cast => CAST_LENGTH,
            Self::Spin => SPIN_LENGTH,
        }
    }
}

#[derive(Default)]
struct Attack {
    animation: Option<(Animation, u8)>,
    ranged_after: i64,
    spin_after: i64,
    strafe: Option<[f64; 3]>,
    swimming: bool,
}

struct Victim {
    id: i32,
    at: [f64; 3],
    eyes: f64,
    width: f64,
}

fn alive_target(world: World<'_>, mage: Entity<'_>) -> Option<Victim> {
    let id = deep_one_combat::target(world, mage)?;
    entities::require().ok()?.with_entity(world, id, |target| {
        (target.flags() & ENTITY_ALIVE != 0).then_some(())?;
        Some(Victim {
            id,
            at: target.view()?.position,
            eyes: target.eye_height()?,
            width: deep_one_combat::width(target)?,
        })
    })?
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}

fn spin(world: World<'_>, mage: Entity<'_>, tick: u8, victim: Option<&Victim>) {
    let (Some(view), Some(body), Ok(entities), Ok(mobs)) = (
        mage.view(),
        mage.body(),
        entities::require(),
        mobs::require(),
    ) else {
        return;
    };
    let mut motion = view.motion.map(|v| v * f64::from(0.6_f32));
    if let Some(victim) = victim {
        let range = distance(view.position, victim.at);
        if range > f64::EPSILON {
            for (i, axis) in motion.iter_mut().enumerate() {
                *axis += (victim.at[i] - view.position[i]) * 0.1 / range;
            }
        }
    }
    mage.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
    if !tick.is_multiple_of(6) {
        return;
    }
    let margin = [2., 0., 2.];
    let min = std::array::from_fn(|i| body.min[i] - margin[i]);
    let max = std::array::from_fn(|i| body.max[i] + margin[i]);
    for id in entities.entities_matching(world, min, max, mage.id(), ENTITY_NON_LIVING) {
        entities.with_entity(world, id, |victim| {
            if abyssal_waves::is_deep_one(victim) || mobs.allied(mage, victim) {
                return;
            }
            let (Some(v), Some(a), Some(b)) = (
                victim.view(),
                deep_one_combat::width(mage),
                deep_one_combat::width(victim),
            ) else {
                return;
            };
            if distance(view.position, v.position) < a + b + 5. {
                deep_one_combat::strike_scaled(
                    world,
                    mage,
                    id,
                    [
                        v.position[0] - view.position[0],
                        v.position[2] - view.position[2],
                    ],
                    0.4,
                    1.,
                );
            }
        });
    }
}

impl StatefulGoal for Attack {
    fn can_start(&mut self, world: World<'_>, mage: Entity<'_>) -> bool {
        alive_target(world, mage).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mage: Entity<'_>) -> bool {
        self.animation.is_some() || self.can_start(world, mage)
    }

    fn tick(&mut self, world: World<'_>, mage: Entity<'_>) {
        let (Ok(ai), Ok(control), Some(view), Some(now)) = (
            mob_ai::require(),
            mob_ai::require_goal_control(),
            mage.view(),
            world.game_time(),
        ) else {
            return;
        };
        let wet = mage.water_contact().is_some_and(|f| f.0);
        if self.swimming != wet
            && ai.set_navigator(
                mage,
                if wet {
                    MobNavigator::AmphibiousSwimmer
                } else {
                    MobNavigator::Flying
                },
            )
        {
            self.swimming = wet;
            if !wet {
                let mut motion = view.motion;
                motion[1] += 0.1;
                mage.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        }
        let victim = alive_target(world, mage);
        if let Some(victim) = &victim {
            let reach = deep_one_combat::width(mage).unwrap_or_default() + victim.width;
            let range = distance(view.position, victim.at);
            ai.look_at(
                mage,
                [victim.at[0], victim.at[1] + victim.eyes, victim.at[2]],
            );
            if range > 20. + reach {
                ai.walk_to(mage, victim.at, 1.2);
            } else if range < 2. + reach && now >= self.spin_after {
                if self.animation.is_none() {
                    self.animation = Some((Animation::Spin, 0));
                    self.spin_after = now
                        .saturating_add(1000 + i64::from(world.random_int(60).unwrap_or_default()));
                }
            } else {
                if let Some(to) = self.strafe.filter(|&to| distance(view.position, to) >= 2.) {
                    ai.walk_to(mage, to, 1.5);
                } else if let (Some(x), Some(y), Some(z)) = (
                    world.random_int(20),
                    world.random_int(2),
                    world.random_int(20),
                ) {
                    let to = [
                        victim.at[0] + f64::from(x - 10),
                        victim.at[1] + f64::from(y),
                        victim.at[2] + f64::from(z - 10),
                    ];
                    let from = [
                        view.position[0],
                        view.position[1] + mage.eye_height().unwrap_or_default(),
                        view.position[2],
                    ];
                    if world.clip_colliders(from, to).is_some_and(|clip| !clip.hit) {
                        self.strafe = Some(to);
                    }
                }
                if self.animation.is_none()
                    && now >= self.ranged_after
                    && control.target_predicates(mage, victim.id)
                        & native_target_predicate::LINE_OF_SIGHT
                        != 0
                {
                    self.animation = Some((Animation::Cast, 0));
                    self.ranged_after = now
                        .saturating_add(30 + i64::from(world.random_int(20).unwrap_or_default()));
                    if let Ok(effects) = effects::require() {
                        effects.play_entity_sound(
                            world,
                            mage.id(),
                            "alexscaves:deep_one_mage_attack",
                            SOUND_HOSTILE,
                            1.,
                            1.,
                        );
                    }
                }
            }
        }
        if let Some((animation, tick)) = self.animation {
            match animation {
                Animation::Spin => spin(world, mage, tick, victim.as_ref()),
                Animation::Cast if tick == CAST_TICK => {
                    if let Some(victim) = victim
                        && let Some(roll) = world.random_int(2)
                    {
                        if roll == 0 {
                            abyssal_waves::spawn_waves(world, mage, victim.at);
                        } else if let Ok(entities) = entities::require() {
                            entities.with_entity(world, victim.id, |victim| {
                                abyssal_water_bolt::spawn_bolt(world, mage, victim)
                            });
                        }
                    }
                }
                Animation::Cast => {}
            }
            self.animation = (tick + 1 < animation.length()).then_some((animation, tick + 1));
        }
    }

    fn stop(&mut self, _: World<'_>, mage: Entity<'_>) {
        self.animation = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mage);
        }
    }
}
