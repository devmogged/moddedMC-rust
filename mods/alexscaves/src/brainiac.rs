//! Alex's Caves 2.0.2 Brainiac ground pursuit, tongue and melee.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{MobNavigator, native_target_predicate},
    content::{World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{
        self, Goal, MobAi, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control,
    },
    mobs::{self, MobsExtension},
};

use crate::radiation::IRRADIATED;

mod barrel;
pub(crate) mod barrel_projectile;

pub(crate) const ID: &str = "alexscaves:brainiac";
pub(crate) fn extra_death_drops(death: &moddedmc_api::living_death::Death<'_>) -> Vec<Vec<u8>> {
    barrel::death(death)
}

const ATTACK: &str = "alexscaves:brainiac_attack";
const LICK: &str = "alexscaves:brainiac_lick";
const THROW: &str = "alexscaves:brainiac_throw";
const ATTACK_ATTRIBUTE: &str = "minecraft:attack_damage";
const LICK_WINDOW: i64 = 20;
const LICK_EXTENSION: i64 = 5;

pub(crate) fn require(content: moddedmc_api::content::Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    entities::require()?.require_extension(EntitiesExtension::CollisionBox)?;
    mobs::require()?.require_extension(MobsExtension::ProjectileImpactActions)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ID)?;
    ai.configure_navigator(reg, ID, MobNavigator::Ground)?;
    let goals = mob_ai::require_goals().map_err(missing)?;
    goals.add(reg, ID, 0, NativeGoal::Swim)?;
    goals.add(
        reg,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    goals.add(
        reg,
        ID,
        3,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    goals.add(reg, ID, 3, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(missing)?;
    for (priority, target) in [
        (2, "minecraft:player"),
        (3, "minecraft:villager"),
        (3, "minecraft:wandering_trader"),
    ] {
        timed.add_target(
            reg,
            ID,
            priority,
            NearestTarget {
                target,
                check_interval: 10,
                check_visibility: true,
                check_can_navigate: false,
            },
        )?;
    }
    timed.add_stroll(reg, ID, 3, 1., 45)?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Hunt>(
            reg,
            &Goal {
                kind: ID,
                key: 0x6272_6169_6e69_6163,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    barrel::register(reg)
}

#[derive(Clone, Copy)]
enum Swing {
    Smash,
    Bite,
    Drink,
    Throw,
}

impl Swing {
    fn multiplier(self) -> Option<f32> {
        match self {
            Self::Smash => Some(2.),
            Self::Bite => Some(1.),
            Self::Drink | Self::Throw => None,
        }
    }

    fn duration(self) -> i64 {
        match self {
            Self::Smash => 20,
            Self::Bite => 25,
            Self::Drink => 75,
            Self::Throw => 30,
        }
    }
}

#[derive(Default)]
struct Hunt {
    swing: Option<(Swing, i64)>,
    next_selector: i64,
    lick: Option<i64>,
    tongue_cooldown: i32,
}

fn quarry(mob: Entity<'_>) -> Option<i32> {
    let id = mob_ai::require().ok()?.target(mob)?;
    (mob_ai::require_goal_control()
        .ok()?
        .target_predicates(mob, id)
        & native_target_predicate::CAN_ATTACK
        != 0)
        .then_some(id)
}

fn sound(world: World<'_>, mob: Entity<'_>, id: &str) {
    if let Ok(api) = effects::require() {
        api.play_entity_sound(world, mob.id(), id, SOUND_HOSTILE, 1., 1.);
    }
}

impl Hunt {
    fn follow(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        target: Entity<'_>,
        ai: MobAi,
        now: i64,
    ) {
        let (Some(own), Some(prey), Some(own_box), Some(prey_box)) =
            (mob.view(), target.view(), mob.body(), target.body())
        else {
            return;
        };
        let [dx, dy, dz] = std::array::from_fn(|i| prey.position[i] - own.position[i]);
        let distance = (dx * dx + dy * dy + dz * dz).sqrt();
        let width = own_box.max[0] - own_box.min[0] + prey_box.max[0] - prey_box.min[0];
        let sees = ai.can_see(mob, target);
        ai.look_at(
            mob,
            [
                prey.position[0],
                (prey_box.min[1] + prey_box.max[1]) * 0.5,
                prey.position[2],
            ],
        );

        // The release goal is on the reduced selector cadence, while its
        // tongue extension and animation frames advance on every body tick.
        let selector = now >= self.next_selector;
        if selector {
            self.next_selector = now.saturating_add(2);
            self.tongue_cooldown = (self.tongue_cooldown - 1).max(0);
        }

        if self
            .lick
            .is_some_and(|started| now - started >= LICK_WINDOW)
            || selector && self.swing.is_none() && !sees
        {
            self.lick = None;
        }
        // The original updates attachment from the current native quarry,
        // not a UUID captured at the start of extension.
        if let Some(started) = self.lick
            && now - started >= LICK_EXTENSION
            && sees
            && distance < 20.
        {
            self.lick = None;
            target.add_effect(IRRADIATED, 400, 0, false, true);
            ai.attack(world, mob, target.id(), 4.);
            // Signed opposite to the close strike: the original pulls its quarry in.
            if let Ok(api) = mobs::require() {
                api.projectile_knockback(target, 0.3, [-dx, -dz], None);
            }
        }

        if let Some((swing, started)) = self.swing {
            let time = now - started;
            if time < swing.duration() {
                if matches!(swing, Swing::Throw) && time >= 15 && barrel::carried(mob) {
                    barrel_projectile::throw_at(world, mob, target);
                }
                // Native hurt cooldown arbitrates repeat contact in the released window.
                if selector
                    && (10..=15).contains(&time)
                    && sees
                    && distance < width + 2.
                    && let Some(multiplier) = swing.multiplier()
                    && let Some(attack) = mob.attribute_value(ATTACK_ATTRIBUTE)
                {
                    ai.attack(world, mob, target.id(), attack as f32 * multiplier);
                    target.add_effect(IRRADIATED, 400, 0, false, true);
                    if let Ok(api) = mobs::require() {
                        api.projectile_knockback(target, 0.3, [dx, dz], None);
                    }
                }
                return;
            }
            self.swing = None;
        }

        if !selector {
            return;
        }
        let health = mobs::require().ok().and_then(|api| api.health(mob));
        let carrying = barrel::carried(mob);
        if carrying
            && health.is_some_and(|(health, maximum)| health < maximum * 0.5)
            && mob.combat_random_int(20) == Some(0)
        {
            self.swing = Some((Swing::Drink, now));
        }
        ai.walk_to(mob, prey.position, 1.2);
        if !sees {
            return;
        }
        if carrying
            && barrel_projectile::available()
            && distance < 20.
            && health.is_some_and(|(health, maximum)| health < maximum * 0.75)
            && mob.combat_random_int(30) == Some(0)
        {
            self.swing = Some((Swing::Throw, now));
            sound(world, mob, THROW);
        }
        if distance < width + 3.5 {
            let Some(roll) = mob.combat_random_int(2) else {
                return;
            };
            self.swing = Some((if roll == 0 { Swing::Smash } else { Swing::Bite }, now));
            sound(world, mob, ATTACK);
        } else if self.lick.is_none()
            && self.tongue_cooldown == 0
            && mob.combat_random_int(16) == Some(0)
            && distance < 25.
            && let Some(delay) = mob.combat_random_int(15)
        {
            self.tongue_cooldown = 15 + delay;
            sound(world, mob, LICK);
            // The cue may start out to 25; attachment itself is strictly under 20.
            self.lick = Some(now);
        }
    }
}

impl StatefulGoal for Hunt {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        quarry(mob).is_some() || matches!(self.swing, Some((Swing::Drink | Swing::Throw, _)))
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        quarry(mob).is_some() || matches!(self.swing, Some((Swing::Drink | Swing::Throw, _)))
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let Some(now) = world.game_time() else { return };
        // The canister is drunk on the body clock, independently of whether
        // the original target is still present at frame 60.
        if let Some((swing, start)) = self.swing {
            let age = now.saturating_sub(start);
            if matches!(swing, Swing::Drink) && age >= 60 && age < swing.duration() {
                barrel::drink(mob);
            }
            if age >= swing.duration() {
                self.swing = None;
            }
        }
        let (Some(id), Ok(ai), Ok(entities)) =
            (quarry(mob), mob_ai::require(), entities::require())
        else {
            return;
        };
        entities.with_entity(world, id, |target| self.follow(world, mob, target, ai, now));
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}
