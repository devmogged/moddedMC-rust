//! Candicorn's ordinary unmounted retaliation, juvenile herd defence and owner defence from 2.0.2.
//! Mounted native tack and rider-driven combat live in riding.
mod riding;
pub(crate) use riding::{interact as interact_tack, tick as tick_ridden};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, StatefulGoal, goal_control},
    mobs::{self, AttributeOperation, MobsExtension},
};

pub(crate) const ID: &str = "alexscaves:candicorn";
const SPEED: &str = "minecraft:movement_speed";
const RUNNING: &str = "alexscaves:candicorn_combat_speed";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    riding::require()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    entities.require_extension(EntitiesExtension::MobGeometry)?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    mobs.require_extension(MobsExtension::AgeAndBreeding)?;
    mobs.require_extension(MobsExtension::PetsSeats)?;
    mobs::require_attribute_modifiers()?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require_goals()?;
    mob_ai::require_stateful_goals()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    riding::register(registry)?;
    let invalid = |_| RegistrationError::InvalidDefinition;
    let goals = mob_ai::require_goals().map_err(invalid)?;
    goals.add(registry, ID, 1, NativeGoal::OwnerHurtByTarget)?;
    goals.add(registry, ID, 2, NativeGoal::OwnerHurtTarget)?;
    goals.add(registry, ID, 3, NativeGoal::JuvenileFamilyRevenge)?;
    mob_ai::require_stateful_goals()
        .map_err(invalid)?
        .add::<Defense>(
            registry,
            &Goal {
                kind: ID,
                key: 0x1ab0_5810_92a8_a6de,
                priority: 4,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )
}

/// The release's possessed Candicorn may not choose a live reciprocal caster's
/// friendly targets. Native retaliation also ignores its own exact logical species.
pub(crate) fn accepts_target(
    world: World<'_>,
    mob: Entity<'_>,
    candidate: Entity<'_>,
    reason: u32,
) -> bool {
    if matches!(reason, abi::target_reason::RETALIATION | abi::target_reason::ALLY_RETALIATION)
        && crate::mob_catalog::logical_entity_id(candidate) == ID
    {
        return false;
    }
    !crate::licowitch::owner_spares(world, crate::licowitch::live_owner(world, mob), candidate)
}

#[derive(Default)]
struct Defense {
    target: Option<i32>,
    stab: Option<u8>,
    run: bool,
    charge: Option<Charge>,
    cooldown: u8,
    since_path: u8,
}

struct Charge {
    origin: [f64; 3],
    destination: [f64; 3],
    ticks: u8,
}

fn difference(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn length2(v: [f64; 3]) -> f64 {
    v.into_iter().map(|v| v * v).sum()
}

fn charge_damage(distance2: f64) -> Option<f32> {
    let distance2 = distance2 as f32;
    (distance2 < 7.0).then_some(7.0 + (7.0 - distance2))
}

fn can_stab(frame: u8) -> bool {
    (9..=12).contains(&frame)
}

#[derive(Debug, PartialEq, Eq)]
enum Opening {
    Stab,
    Charge,
    Chase,
    Hold,
}

fn opening(distance: f64, close: f64, visible: bool, cooldown: u8) -> Opening {
    if visible && distance < close {
        Opening::Stab
    } else if visible && distance > close && distance < 15.0 && cooldown == 0 {
        Opening::Charge
    } else if distance > close {
        Opening::Chase
    } else {
        Opening::Hold
    }
}

impl Defense {
    fn set_running(&mut self, mob: Entity<'_>, running: bool) {
        if self.run == running {
            return;
        }
        let Ok(attributes) = mobs::require_attribute_modifiers() else {
            return;
        };
        if running {
            // The release raises movement speed from 0.25 to 0.50.
            self.run = attributes.set(
                mob,
                SPEED,
                RUNNING,
                0.25,
                AttributeOperation::AddValue,
                false,
            );
        } else {
            attributes.remove(mob, SPEED, RUNNING);
            self.run = false;
        }
    }
}

impl StatefulGoal for Defense {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(registry), Ok(api), Ok(ai)) =
            (mobs::require(), entities::require(), mob_ai::require())
        else {
            return false;
        };
        let owner = registry.pet_owner(mob);
        // The released melee goal admits any adult with a valid target, not merely a tame
        // owner's defender. Entity::age is lifetime ticks; use native growth age instead.
        if crate::mob_catalog::logical_entity_id(mob) != ID
            || !registry.passengers(mob).is_empty()
            || registry.age(mob).is_none_or(|age| age < 0)
            || mob.flags() & abi::ENTITY_PASSENGER != 0
            || mob
                .opaque_data("alexscaves:dinosaur_command")
                .is_some_and(|bytes| bytes.first() == Some(&1))
        {
            return false;
        }
        self.target = ai.target(mob).filter(|&id| {
            api.with_entity(world, id, |other| {
                other.flags() & abi::ENTITY_ALIVE != 0
                    && !owner.is_some_and(|owner| registry.uuid(other) == Some(owner))
                    && !registry.allied(mob, other)
                    && accepts_target(world, mob, other, abi::target_reason::UNKNOWN)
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
        self.set_running(mob, false);
        *self = Self::default();
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(view), Some(body), Ok(api), Ok(ai), Ok(registry)) = (
            self.target,
            mob.view(),
            mob.body(),
            entities::require(),
            mob_ai::require(),
            mobs::require(),
        ) else {
            return;
        };
        let Some((position, eye, width, visible)) = api
            .with_entity(world, id, |target| {
                let p = target.view()?.position;
                let shape = target.body()?;
                Some((
                    p,
                    [p[0], p[1] + target.eye_height()?, p[2]],
                    shape.max[0] - shape.min[0],
                    ai.can_see(mob, target),
                ))
            })
            .flatten()
        else {
            return;
        };
        let distance = length2(difference(position, view.position)).sqrt();
        let close = width + body.max[0] - body.min[0] + 0.5;
        self.cooldown = self.cooldown.saturating_sub(1);
        ai.look_at(mob, eye);
        if let Some(frame) = self.stab {
            ai.stop(mob);
            self.stab = (frame < 24).then_some(frame + 1);
            if can_stab(frame)
                && let Some(amount) = mob.attribute_value("minecraft:attack_damage")
                && ai.attack(world, mob, id, amount as f32)
            {
                api.with_entity(world, id, |target| {
                    let [x, _, z] = difference(position, view.position);
                    registry.projectile_knockback(target, f64::from(0.6_f32), [x, z], None);
                });
            }
            return;
        }

        if let Some(mut charge) = self.charge.take() {
            ai.stop(mob);
            let owner = registry.pet_owner(mob);
            charge.ticks += 1;
            // Host wall overlap is conservative; exact wide eye-plane wall checks
            // for the Java model are not claimed by this first server subset.
            if charge.ticks > 100 || mob.in_wall() != Some(false) {
                self.set_running(mob, false);
                return;
            }
            let delta = difference(charge.destination, charge.origin);
            let length = length2(delta).sqrt();
            if length <= 1e-4 {
                return;
            }
            let motion = std::array::from_fn(|i| view.motion[i] * 0.9 + delta[i] / length * 0.85);
            mob.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion,
                ..Default::default()
            });
            let flat = delta[0].hypot(delta[2]);
            if flat > 1e-4 {
                let nose = [
                    view.position[0] + delta[0] / flat,
                    view.position[1],
                    view.position[2] + delta[2] / flat,
                ];
                for candidate in api.entities_in(
                    world,
                    body.min.map(|p| p - 3.5),
                    body.max.map(|p| p + 3.5),
                    mob.id(),
                ) {
                    api.with_entity(world, candidate, |other| {
                        if other.flags() & (abi::ENTITY_ALIVE | abi::ENTITY_NON_LIVING)
                            != abi::ENTITY_ALIVE
                            // CandicornEntity is a TamableAnimal in the release.
                            // The horse carrier doesn't include its saved owner in allied().
                            || owner.is_some_and(|owner| registry.uuid(other) == Some(owner))
                            || (owner.is_some() && registry.allied(mob, other))
                            || crate::mob_catalog::logical_entity_id(other) == ID
                            || matches!(registry.game_mode(other), Some(1 | 3))
                        {
                            return;
                        }
                        let Some(pose) = other.view() else {
                            return;
                        };
                        let offset = difference(pose.position, nose);
                        if let Some(amount) = charge_damage(length2(offset)) {
                            ai.attack(world, mob, candidate, amount);
                            registry.projectile_knockback(other, 2.0, [offset[0], offset[2]], None);
                        }
                    });
                }
            }
            if charge.ticks >= 5
                && visible
                && (distance < close
                    || length2(difference(view.position, charge.destination)) < close * close)
            {
                self.cooldown = 100;
            } else {
                self.charge = Some(charge);
            }
            self.set_running(mob, true);
            return;
        }

        match opening(distance, close, visible, self.cooldown) {
            Opening::Stab => self.stab = Some(0),
            Opening::Charge => {
                self.charge = Some(Charge {
                    origin: view.position,
                    destination: position,
                    ticks: 0,
                });
            }
            Opening::Chase => {
                self.since_path = self.since_path.saturating_sub(1);
                if self.since_path == 0 {
                    ai.walk_to(mob, position, 1.0);
                    self.since_path = 4;
                }
                self.set_running(mob, true);
            }
            Opening::Hold => self.set_running(mob, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_opening_requires_visibility_and_strict_charge_corridor() {
        assert_eq!(opening(2.49, 2.5, true, 0), Opening::Stab);
        assert_eq!(opening(2.5, 2.5, true, 0), Opening::Hold);
        assert_eq!(opening(2.5, 2.5, false, 0), Opening::Hold);
        assert_eq!(opening(2.51, 2.5, true, 0), Opening::Charge);
        assert_eq!(opening(14.99, 2.5, true, 0), Opening::Charge);
        assert_eq!(opening(15.0, 2.5, true, 0), Opening::Chase);
        assert_eq!(opening(8.0, 2.5, false, 0), Opening::Chase);
        assert_eq!(opening(8.0, 2.5, true, 1), Opening::Chase);
    }

    #[test]
    fn release_stab_frame_and_charge_squared_distance_boundaries() {
        assert!(!can_stab(8));
        assert!((9..=12).all(can_stab));
        assert!(!can_stab(13));
        assert_eq!(charge_damage(0.0), Some(14.0));
        assert_eq!(charge_damage(4.0), Some(10.0));
        assert_eq!(charge_damage(7.0), None);
    }
}
