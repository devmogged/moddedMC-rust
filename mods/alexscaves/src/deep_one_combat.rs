//! The ordinary Deep One's 2.0.2 target, pursuit, scratch and bite.
//! The Knight's charged trident and the Mage's magic are distinct behaviors.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{self, MobNavigator, native_target_predicate},
    content::World,
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control},
    mobs,
};

pub(crate) const ID: &str = "alexscaves:deep_one";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::WaterContact,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::WorldRandom,
        EntitiesExtension::Carriers,
        EntitiesExtension::Data,
    ] {
        entities.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::RuntimeNavigator)?;
    ai.require_extension(MobAiExtension::RandomGroundAway)?;
    ai.require_extension(MobAiExtension::DirectionalSensing)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_goals()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_timed_goals()?;
    mobs::require_behavior()?;
    mobs::require_policies()?;
    crate::deep_one_social::corner::require()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    register_goals::<Attack>(reg, ID, 0x6465_6570_2d6d_656c)
}

pub(crate) fn register_goals<G: StatefulGoal>(
    reg: &mut Registry<'_>,
    kind: &str,
    key: u64,
) -> Result<(), RegistrationError> {
    register_goals_with_navigator::<G>(reg, kind, key, MobNavigator::Ground)
}

pub(crate) fn register_goals_with_navigator<G: StatefulGoal>(
    reg: &mut Registry<'_>,
    kind: &str,
    key: u64,
    navigator: MobNavigator,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    // The three released Deep Ones extend PathfinderMob, not undead.
    // Restore daylight behavior without changing environmental fire damage.
    mobs::require_policies()
        .map_err(missing)?
        .set_daylight_burning(reg, kind, false)?;
    ai.replace_goals(reg, kind)?;
    ai.configure_navigator(reg, kind, navigator)?;
    // The three kinds inherit DeepOneBaseEntity's in-wall-only immunity.
    ai.on_hurt(reg, kind, crate::mob_catalog::before_hurt)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(reg, kind, crate::mob_catalog::move_control)?;
    let native = mob_ai::require_goals().map_err(missing)?;
    native.add(
        reg,
        kind,
        1,
        NativeGoal::FamilyRevenge {
            members: &[ID, crate::deep_one_knight::ID, crate::deep_one_mage::ID],
        },
    )?;
    native.add(
        reg,
        kind,
        5,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 16.,
        },
    )?;
    native.add(reg, kind, 5, NativeGoal::LookAround)?;
    crate::deep_one_social::register(reg, kind)?;
    mob_ai::require_timed_goals().map_err(missing)?.add_target(
        reg,
        kind,
        2,
        NearestTarget {
            target: "minecraft:player",
            check_interval: 10,
            check_visibility: false,
            check_can_navigate: true,
        },
    )?;
    mob_ai::require_stateful_goals().map_err(missing)?.add::<G>(
        reg,
        &Goal {
            kind,
            key,
            priority: 0,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )
}

#[derive(Clone, Copy)]
pub(crate) enum Move {
    Bite,
    Scratch,
}

impl Move {
    pub(crate) fn duration(self) -> u8 {
        match self {
            Self::Bite => 8,
            Self::Scratch => 22,
        }
    }

    pub(crate) fn connects(self, tick: u8) -> bool {
        match self {
            Self::Bite => (4..=7).contains(&tick),
            Self::Scratch => (6..=8).contains(&tick) || (13..=15).contains(&tick),
        }
    }
}

#[derive(Default)]
struct Attack {
    sequence: Option<(Move, u8)>,
    swimming: bool,
}

pub(crate) fn target(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    if crate::deep_one_barter::combat_locked(world, mob) {
        return None;
    }
    let id = mob_ai::require().ok()?.target(mob)?;
    if crate::magic_conch::rejects_escort_target(world, mob, id) {
        return None;
    }
    let flags = mob_ai::require_goal_control()
        .ok()?
        .target_predicates(mob, id);
    let required = native_target_predicate::VALID | native_target_predicate::CAN_ATTACK;
    (flags & required == required).then_some(id)
}

pub(crate) fn width(entity: Entity<'_>) -> Option<f64> {
    let body = entity.body()?;
    Some(body.max[0] - body.min[0])
}

impl StatefulGoal for Attack {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        target(world, mob).is_some()
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Ok(entities), Some(id), Some(view), Some(own_width)) = (
            mob_ai::require(),
            entities::require(),
            target(world, mob),
            mob.view(),
            width(mob),
        ) else {
            return;
        };
        let Some(Some((enemy, height, target_width))) =
            entities.with_entity(world, id, |candidate| {
                Some((
                    candidate.view()?.position,
                    candidate.eye_height()?,
                    width(candidate)?,
                ))
            })
        else {
            return;
        };
        let mut eyes = enemy;
        eyes[1] += height;
        ai.look_at(mob, eyes);
        let wet = mob.water_contact().is_some_and(|contact| contact.0);
        if self.swimming != wet
            && ai.set_navigator(
                mob,
                if wet {
                    MobNavigator::AmphibiousSwimmer
                } else {
                    MobNavigator::Ground
                },
            )
        {
            self.swimming = wet;
        }
        let sums = own_width + target_width;
        let diff: [f64; 3] = std::array::from_fn(|axis| enemy[axis] - view.position[axis]);
        let distance = diff.into_iter().map(|n| n * n).sum::<f64>().sqrt();
        if self.sequence.is_none()
            && distance < sums + 1.0
            && let Some(choice) = mob.world_random_int(2)
        {
            self.sequence = Some((
                if choice == 0 {
                    Move::Bite
                } else {
                    Move::Scratch
                },
                0,
            ));
            if let Ok(effects) = effects::require() {
                effects.play_entity_sound(
                    world,
                    mob.id(),
                    "alexscaves:deep_one_attack",
                    SOUND_HOSTILE,
                    1.,
                    1.,
                );
            }
        }
        if distance > sums + 4.0 {
            ai.walk_to(mob, enemy, 1.3);
        }
        let Some((sequence, elapsed)) = self.sequence else {
            return;
        };
        let elapsed = elapsed + 1;
        self.sequence = (elapsed < sequence.duration()).then_some((sequence, elapsed));
        if !sequence.connects(elapsed) || distance >= sums + 5.0 {
            return;
        }
        strike(world, mob, id, [diff[0], diff[2]]);
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.sequence = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
            if self.swimming && ai.set_navigator(mob, MobNavigator::Ground) {
                self.swimming = false;
            }
        }
    }
}

pub(crate) fn strike(world: World<'_>, mob: Entity<'_>, id: i32, direction: [f64; 2]) {
    strike_scaled(world, mob, id, direction, 1., 0.25);
}

pub(crate) fn strike_scaled(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    direction: [f64; 2],
    scale: f32,
    knockback: f32,
) {
    let (Ok(control), Ok(ai), Ok(entities), Some(amount)) = (
        mob_ai::require_goal_control(),
        mob_ai::require(),
        entities::require(),
        mob.attribute_value("minecraft:attack_damage"),
    ) else {
        return;
    };
    if control.target_predicates(mob, id) & native_target_predicate::LINE_OF_SIGHT == 0 {
        return;
    }
    // Original uses the live computed attack attribute and applies its
    // own knockback even when vanilla hurt immunity refuses repeat damage.
    let amount = amount as f32 * scale;
    entities.with_entity(world, id, |entity| {
        if crate::deep_one_reputation::friendly_to(world, mob, entity) {
            return;
        }
        ai.attack(world, mob, id, amount);
        if let Ok(mobs) = mobs::require() {
            mobs.projectile_knockback(entity, f64::from(knockback * scale), direction, None);
        }
        if let (Some(mount), Some(view)) = (entity.vehicle(), entity.view()) {
            entities.with_entity(world, mount, |vehicle| {
                vehicle.change(&abi::EntityChange {
                    mask: abi::SET_MOTION,
                    motion: view.motion,
                    ..Default::default()
                });
                vehicle.hurt_by(mob.id(), "minecraft:mob_attack", amount);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::Move;

    #[test]
    fn released_scratch_has_two_windows_and_bite_one() {
        assert_eq!(
            (0..Move::Scratch.duration())
                .filter(|&tick| Move::Scratch.connects(tick))
                .collect::<Vec<_>>(),
            [6, 7, 8, 13, 14, 15]
        );
        assert_eq!(
            (0..Move::Bite.duration())
                .filter(|&tick| Move::Bite.connects(tick))
                .collect::<Vec<_>>(),
            [4, 5, 6, 7]
        );
    }
}
