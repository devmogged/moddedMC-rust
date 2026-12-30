//! Exact ordinary Caniac combat timing, excluding Licowitch possession and presentation.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, World},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control},
    mobs::{self, AttributeOperation, MobsExtension},
};

pub(crate) const ID: &str = "alexscaves:caniac";
const SPEED: &str = "minecraft:movement_speed";
const RUNNING: &str = "alexscaves:caniac_pursuit_speed";

pub(crate) fn require(_: Content) -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    entities.require_extension(EntitiesExtension::CombatRandom)?;
    entities.require_extension(EntitiesExtension::DominantArm)?;
    entities.require_extension(EntitiesExtension::MobGeometry)?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    mobs.require_extension(MobsExtension::PetsSeats)?;
    mobs::require_attribute_modifiers()?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_native_panic_state()?;
    mob_ai::require_goals()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(invalid)?;
    ai.replace_goals(registry, ID)?;
    let goals = mob_ai::require_goals().map_err(invalid)?;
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
            range: 15.0,
        },
    )?;
    goals.add(registry, ID, 5, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(invalid)?;
    timed.add_stroll(registry, ID, 3, 1.0, 45)?;
    timed.add_target(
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
    let stateful = mob_ai::require_stateful_goals().map_err(invalid)?;
    stateful.add::<WolfAvoid>(
        registry,
        &Goal {
            kind: ID,
            key: 0x52b1_13a4_2c4d_e671,
            priority: 1,
            controls: goal_control::MOVE,
        },
    )?;
    stateful.add::<Combat>(
        registry,
        &Goal {
            kind: ID,
            key: 0x9444_bf93_4372_d671,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

#[derive(Default)]
struct Arms {
    angles: [f32; 2],
    secondary: bool,
}

fn wrapped(angle: f32) -> f32 {
    (angle + 180.0).rem_euclid(360.0) - 180.0
}

impl Arms {
    fn step(&mut self, speed: f32, main: usize) -> [bool; 2] {
        self.angles[main] += speed;
        self.secondary |= self.angles[main] % 360.0 > 180.0;
        if self.secondary {
            self.angles[1 - main] += speed;
        }
        self.angles = self.angles.map(|angle| angle % 360.0);
        self.angles.map(|angle| wrapped(angle) % 180.0 > 75.0)
    }

    fn settle(&mut self, by: f32) {
        self.secondary = false;
        self.angles = self.angles.map(|angle| {
            let delta = wrapped(angle);
            delta - delta.clamp(-by, by)
        });
    }
}

fn pulse(age: u8) -> (bool, bool, bool) {
    ((11..=13).contains(&age), age > 15, (20..=22).contains(&age))
}

#[derive(Default)]
struct Combat {
    arms: Arms,
    target: Option<i32>,
    chase: u8,
    lunge: Option<u8>,
    running: bool,
    path_in: u8,
}

impl Combat {
    fn running(&mut self, mob: Entity<'_>, want: bool) {
        if want == self.running {
            return;
        }
        let Ok(attributes) = mobs::require_attribute_modifiers() else {
            return;
        };
        // An unsaved modifier avoids persisting pursuit speed if the entity unloads.
        if want {
            self.running = attributes.set(
                mob,
                SPEED,
                RUNNING,
                0.15,
                AttributeOperation::AddValue,
                false,
            );
        } else {
            attributes.remove(mob, SPEED, RUNNING);
            self.running = false;
        }
    }
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn length(v: [f64; 3]) -> f64 {
    v.into_iter().map(|x| x * x).sum::<f64>().sqrt()
}

// Entity.distanceTo returns a float: cast each coordinate delta to f32,
// then square and sum in f32 before Mth.sqrt's f64 sqrt and f32 result.
fn released_distance(displacement: [f64; 3]) -> f32 {
    let [x, y, z] = displacement.map(|delta| delta as f32);
    f64::from((x * x + y * y) + z * z).sqrt() as f32
}

fn released_reach(width_a: f64, width_b: f64) -> f32 {
    width_a as f32 + width_b as f32
}

fn motion(entity: Entity<'_>, value: [f64; 3]) {
    entity.change(&abi::EntityChange {
        mask: abi::SET_MOTION,
        motion: value,
        ..Default::default()
    });
}

fn hand_center(position: [f64; 3], yaw: f32, scale: f64, side: usize) -> [f64; 3] {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let x = if side == 0 { 0.75 } else { -0.75 };
    [
        position[0] + scale * (x * cos - 1.25 * sin),
        position[1] + scale,
        position[2] + scale * (x * sin + 1.25 * cos),
    ]
}

fn sweep(world: World<'_>, mob: Entity<'_>, pose: abi::EntityView, hand: usize) {
    let (Ok(entities), Ok(mobs), Ok(ai), Some(damage), Some(scale), Some(roll)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        mob.attribute_value("minecraft:attack_damage"),
        mob.attribute_value("minecraft:scale"),
        mob.combat_random_float(),
    ) else {
        return;
    };
    let owner = crate::licowitch::live_owner(world, mob);
    let center = hand_center(pose.position, pose.body_yaw, scale, hand);
    let strong = roll < 0.1;
    let amount = damage as f32 * if strong { 1.5 } else { 1.0 };
    for id in entities.entities_matching(
        world,
        center.map(|x| x - 1.0),
        center.map(|x| x + 1.0),
        mob.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        let contact = entities.with_entity(world, id, |other| {
            if !mobs.health(other).is_some_and(|(health, _)| health > 0.0)
                || matches!(mobs.game_mode(other), Some(1 | 3))
                || crate::mob_catalog::logical_entity_id(other) == ID
                || mobs.allied(other, mob)
            {
                return Ok(None);
            }
            if crate::licowitch::owner_spares(world, owner, other) {
                // The released arm swing ends here, rather than hitting any
                // remaining candidates after its caster's protected creature.
                return Err(());
            }
            Ok(other.view().and_then(|view| {
                let direction = delta(view.position, pose.position);
                (released_distance(direction) < 3.15).then_some(direction)
            }))
        });
        let (x, z) = match contact {
            Some(Ok(Some([x, _, z]))) => (x, z),
            Some(Err(())) => return,
            _ => continue,
        };
        if ai.attack(world, mob, id, amount) {
            entities.with_entity(world, id, |other| {
                mobs.projectile_knockback(
                    other,
                    if strong { 1.0 } else { f64::from(0.1_f32) },
                    [x, z],
                    None,
                );
            });
        }
    }
}

impl StatefulGoal for Combat {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.target = mob_ai::require()
            .ok()
            .and_then(|ai| ai.target(mob))
            .filter(|&id| {
                entities::require()
                    .ok()
                    .and_then(|api| {
                        api.with_entity(world, id, |entity| {
                            entity.flags() & ENTITY_ALIVE != 0
                                && !crate::licowitch::owner_spares(
                                    world,
                                    crate::licowitch::live_owner(world, mob),
                                    entity,
                                )
                        })
                    })
                    .unwrap_or(false)
            });
        self.target.is_some()
    }
    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        self.running(mob, false);
        *self = Self::default();
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(pose), Some(body), Ok(api), Ok(ai)) = (
            self.target,
            mob.view(),
            mob.body(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return;
        };
        let Some((other, width, eyes, sight)) = api
            .with_entity(world, id, |target| {
                if crate::licowitch::owner_spares(
                    world,
                    crate::licowitch::live_owner(world, mob),
                    target,
                ) {
                    return None;
                }
                let other = target.view()?;
                let shape = target.body()?;
                let eye = [
                    other.position[0],
                    other.position[1] + target.eye_height()?,
                    other.position[2],
                ];
                Some((
                    other,
                    shape.max[0] - shape.min[0],
                    eye,
                    ai.can_see(mob, target),
                ))
            })
            .flatten()
        else {
            return;
        };
        let displacement = delta(other.position, pose.position);
        let distance = released_distance(displacement);
        ai.look_at(mob, eyes);
        if let Some(age) = self.lunge {
            self.arms.settle(40.0);
            self.lunge = (age < 34).then_some(age + 1);
            ai.stop(mob);
            let (launch, pull, hit) = pulse(age);
            // The source uses the separate double-precision Vec3 normal
            // here; the float distance above only selects the attack gates.
            let magnitude = length(displacement);
            if launch && magnitude > 0.0 {
                let [x, y, z] = std::array::from_fn(|i| {
                    pose.motion[i] + displacement[i] / magnitude * f64::from(1.3_f32)
                });
                motion(mob, [x, y + 0.35, z]);
            }
            if pull && distance < 10.0 {
                api.with_entity(world, id, |target| {
                    motion(
                        target,
                        std::array::from_fn(|i| {
                            other.motion[i] * f64::from(0.3_f32) - 0.1 * displacement[i]
                        }),
                    )
                });
                if hit && sight && distance < 3.5 {
                    ai.attack(world, mob, id, 3.0);
                }
            }
            return;
        }
        self.chase = self.chase.saturating_add(1).min(6);
        let reach = released_reach(width, body.max[0] - body.min[0]);
        let running = distance > reach;
        self.running(mob, running);
        self.path_in = self.path_in.saturating_sub(1);
        if running {
            if self.path_in == 0 {
                ai.walk_to(mob, other.position, 1.0);
                self.path_in = 4;
            }
            if distance > 4.0 && distance < 12.0 && mob.combat_random_int(15) == Some(0) {
                self.lunge = Some(0);
            }
        } else {
            ai.stop(mob);
        }
        let dominant = usize::from(mob.is_right_handed().unwrap_or(true));
        for (hand, enabled) in self
            .arms
            .step(f32::from(self.chase) * 5.0, dominant)
            .into_iter()
            .enumerate()
        {
            if enabled {
                sweep(world, mob, pose, hand);
            }
        }
    }
}

#[derive(Default)]
struct WolfAvoid {
    wolf: Option<i32>,
    destination: Option<[f64; 3]>,
    repath_in: u8,
}

impl StatefulGoal for WolfAvoid {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(own), Ok(api), Ok(ai)) = (mob.view(), entities::require(), mob_ai::require())
        else {
            return false;
        };
        let nearest = api
            .entities_matching(
                world,
                [
                    own.position[0] - 10.0,
                    own.position[1] - 3.0,
                    own.position[2] - 10.0,
                ],
                [
                    own.position[0] + 10.0,
                    own.position[1] + 3.0,
                    own.position[2] + 10.0,
                ],
                mob.id(),
                moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
            )
            .into_iter()
            .filter_map(|id| {
                api.with_entity(world, id, |wolf| {
                    (wolf.registry_id() == "minecraft:wolf"
                        && crate::mob_catalog::logical_entity_id(wolf) == "minecraft:wolf"
                        && wolf.flags() & ENTITY_ALIVE != 0
                        && ai.can_see(mob, wolf))
                    .then(|| {
                        wolf.view().map(|wolf| {
                            (
                                id,
                                wolf.position,
                                length(delta(own.position, wolf.position)),
                            )
                        })
                    })
                    .flatten()
                })
                .flatten()
            })
            .filter(|&(_, _, range)| range < 10.0)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((id, at, old_range)) = nearest else {
            return false;
        };
        let Some(destination) = ai.sample_land_pos(mob, 16, 7, Some(at)) else {
            return false;
        };
        if length(delta(destination, at)) < old_range {
            return false;
        }
        self.wolf = Some(id);
        self.destination = Some(destination);
        true
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        self.wolf.is_some()
            && mob_ai::require()
                .ok()
                .and_then(|ai| ai.navigation_waypoint(mob))
                .is_some()
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let (Ok(ai), Some(destination)) = (mob_ai::require(), self.destination) {
            ai.walk_to(mob, destination, 1.0);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        *self = Self::default();
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.repath_in = self.repath_in.saturating_sub(1);
        if self.repath_in != 0 {
            return;
        }
        let (Some(wolf), Some(destination), Some(own), Ok(api), Ok(ai)) = (
            self.wolf,
            self.destination,
            mob.view(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return;
        };
        let close = api
            .with_entity(world, wolf, |wolf| {
                wolf.view()
                    .is_some_and(|wolf| length(delta(own.position, wolf.position)) < 7.0)
            })
            .unwrap_or(false);
        ai.walk_to(mob, destination, if close { 1.2 } else { 1.0 });
        self.repath_in = 5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lunge_pulses_do_not_overlap_and_damage_is_strictly_bounded() {
        assert_eq!(
            (0..35).filter(|&age| pulse(age).0).collect::<Vec<_>>(),
            [11, 12, 13]
        );
        assert_eq!(
            (0..35).filter(|&age| pulse(age).2).collect::<Vec<_>>(),
            [20, 21, 22]
        );
        assert!(!pulse(15).1 && pulse(16).1);
    }

    #[test]
    fn released_float_distance_controls_the_strict_strike_and_lunge_boundaries() {
        // The narrower double-precision values used by the old port would
        // be on the other side of each strict release threshold.
        assert!(length([3.15, 0., 0.]) < f64::from(3.15_f32));
        assert_eq!(released_distance([3.15, 0., 0.]), 3.15);
        assert!(released_distance([3.149_999_9, 0., 0.]) < 3.15);
        assert_eq!(released_distance([4.000_000_1, 0., 0.]), 4.);
        assert_eq!(released_distance([0., 11.999_999_8, 0.]), 12.);
        assert_eq!(released_distance([0., 0., 9.999_999_8]), 10.);
        assert_eq!(released_distance([0., 0., 3.499_999_9]), 3.5);
        assert_eq!(released_distance([3., 4., 12.]), 13.);
        let non_axis = [0.005, 0.27, 3.138_403_256_434_711];
        assert_eq!(released_distance(non_axis).to_bits(), 0x4049_9999);
        assert_eq!((length(non_axis) as f32).to_bits(), 0x4049_999a);
        assert_eq!(released_reach(0.1, 0.6).to_bits(), 0x3f33_3334);
        assert_eq!(((0.1_f64 + 0.6) as f32).to_bits(), 0x3f33_3333);
    }

    #[test]
    fn dominant_sweep_precedes_secondary_and_mirrors_for_either_hand() {
        for main in 0..=1 {
            let mut arms = Arms::default();
            assert!(!(0..2).any(|_| arms.step(30.0, main).into_iter().any(|p| p)));
            let first = arms.step(30.0, main);
            assert!(first[main] && !first[1 - main]);
            for _ in 0..3 {
                arms.step(30.0, main);
            }
            assert!(!arms.secondary);
            arms.step(30.0, main);
            assert!(arms.secondary);
            assert_eq!(arms.angles[1 - main], 30.0);
        }
        assert_eq!(hand_center([0.0; 3], 0.0, 2.0, 0), [1.5, 2.0, 2.5]);
    }
}
