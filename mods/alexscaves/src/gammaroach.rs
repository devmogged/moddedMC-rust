//! 2.0.2 Gammaroach ram, defensive spray and Spelunkie bribe.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_LIVING, MobNavigator, native_target_predicate},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_NEUTRAL},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mob_ai::{self, Goal, MobAi, MobAiExtension, NativeGoal, StatefulGoal, goal_control},
    mobs::{self, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation, SpawnRule},
};

pub(crate) const ID: &str = "alexscaves:gammaroach";
const IRRADIATED: &str = "alexscaves:irradiated";
const FED: &str = "alexscaves:gammaroach_fed";
const CARGO: &str = "alexscaves:gammaroach_cargo";
const RAM: &str = "alexscaves:gammaroach_ram";
const SPRAY: &str = "alexscaves:gammaroach_spray";
// Keep the existing opaque key: old saves used an eight-byte absolute deadline,
// while four bytes now hold the released remaining loaded-tick budget.
const SPRAY_COOLDOWN: &str = "alexscaves:gammaroach_spray_ready";
const SPRAY_COOLDOWN_MIN: i32 = 10_000;
const SPRAY_COOLDOWN_RANGE: i32 = 24_000;
const RAM_TICKS: i64 = 25;
const SPRAY_TICKS: i64 = 40;
const SPRAY_DELAY: i64 = 10;
const TOXIC_CAVES: &str = "alexscaves:toxic_caves";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    content.require_extension(WorldExtension::SkyLight)?;
    content.require_extension(WorldExtension::RawBrightness)?;
    content.require_extension(WorldExtension::Weather)?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Data,
        EntitiesExtension::Movement,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::DamageAccepted,
        EntitiesExtension::WorldRandom,
        EntitiesExtension::CombatRandom,
    ] {
        entities.require_extension(extension)?;
    }
    entities.require_extension(EntitiesExtension::EnemyClass)?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::DamageSource)?;
    ai.require_extension(MobAiExtension::NavigationQueries)?;
    ai.require_extension(MobAiExtension::RuntimeNavigator)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_goals()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    mobs.require_extension(MobsExtension::NaturalSpawns)?;
    mobs::require_lifecycle()?;
    interaction::require()?.require_extension(InteractionExtension::MobUse)?;
    let fx = effects::require()?;
    fx.require_custom_effects()?;
    fx.require_effect_veto()?;
    fx.require_entity_sound()?;
    fx.require_registered_cloud()
}

pub(crate) fn register(reg: &mut Registry<'_>, rule: SpawnRule) -> Result<(), RegistrationError> {
    let invalid = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(invalid)?;
    ai.replace_goals(reg, ID)?;
    ai.configure_navigator(reg, ID, MobNavigator::Ground)?;
    let goals = mob_ai::require_goals().map_err(invalid)?;
    goals.add(reg, ID, 0, NativeGoal::Swim)?;
    goals.add(
        reg,
        ID,
        3,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    goals.add(reg, ID, 4, NativeGoal::LookAround)?;
    mob_ai::require_timed_goals()
        .map_err(invalid)?
        .add_stroll(reg, ID, 2, 1., 45)?;
    mob_ai::require_stateful_goals()
        .map_err(invalid)?
        .add::<Ram>(
            reg,
            &Goal {
                kind: ID,
                key: 0x6761_6d6d_6172_6f61,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )?;
    mobs::require_lifecycle().map_err(invalid)?.configure(
        reg,
        ID,
        moddedmc_api::mobs::carrier_behavior::NON_CONTROLLING_MOB_RIDERS,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    interaction::require()
        .map_err(invalid)?
        .on_use_mob(reg, ID, crate::mob_catalog::interact)?;
    entities::require().map_err(invalid)?.on_damage_accepted(
        reg,
        ID,
        crate::mob_catalog::accepted_hurt,
    )?;
    effects::require()
        .map_err(invalid)?
        .on_effect(reg, ID, crate::mob_catalog::effect_allowed)?;
    mobs::require().map_err(invalid)?.add_spawn(
        reg,
        &Spawn {
            kind: ID,
            biomes: TOXIC_CAVES,
            category: SpawnCategory::Ambient,
            weight: 55,
            min_count: 8,
            max_count: 8,
            location: SpawnLocation::OnGroundDefaultMob,
            carrier_rules: false,
        },
        rule,
    )
}

pub(crate) fn natural_spawn(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // GammaroachEntity.checkGammaroachSpawnRules uses default mob placement,
    // then its released sky and darkness rolls, not a carrier Silverfish rule.
    check.biome == TOXIC_CAVES
        && world
            .sky_light(check.position)
            .zip(world.random_int(32))
            .is_some_and(|(light, roll)| i32::from(light) <= roll)
        && (if world.is_thundering() {
            Some(10)
        } else {
            world.sky_darken()
        })
        .and_then(|darken| world.raw_brightness(check.position, darken))
        .zip(world.random_int(8))
        .is_some_and(|(light, roll)| i32::from(light) <= roll)
}

fn read_time(mob: Entity<'_>, key: &str) -> Option<i64> {
    Some(i64::from_le_bytes(mob.opaque_data(key)?.try_into().ok()?))
}

fn write_time(mob: Entity<'_>, key: &str, time: i64) -> bool {
    mob.set_opaque_data(key, &time.to_le_bytes())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SprayCooldown {
    Loaded(i32),
    Legacy(i32),
}

impl SprayCooldown {
    fn decode(bytes: &[u8], now: i64) -> Option<Self> {
        let value = match bytes.len() {
            4 => Self::Loaded(i32::from_le_bytes(bytes.try_into().ok()?)),
            8 => {
                let deadline = i64::from_le_bytes(bytes.try_into().ok()?);
                let remaining = i32::try_from(deadline.saturating_sub(now).max(0)).ok()?;
                Self::Legacy(remaining)
            }
            _ => return None,
        };
        (0..SPRAY_COOLDOWN_MIN + SPRAY_COOLDOWN_RANGE)
            .contains(&value.remaining())
            .then_some(value)
    }

    fn remaining(self) -> i32 {
        match self {
            Self::Loaded(remaining) | Self::Legacy(remaining) => remaining,
        }
    }

    fn after_tick(self) -> i32 {
        match self {
            Self::Loaded(remaining) => remaining.saturating_sub(1).max(0),
            // The old absolute deadline has already elapsed through this
            // game's current tick. Convert at that boundary, not twice.
            Self::Legacy(remaining) => remaining,
        }
    }
}

fn spray_available(mob: Entity<'_>, now: i64) -> bool {
    mob.opaque_data(SPRAY_COOLDOWN).is_none_or(|bytes| {
        SprayCooldown::decode(&bytes, now).is_some_and(|value| value.remaining() == 0)
    })
}

fn tick_spray_cooldown(mob: Entity<'_>, now: i64) {
    let Some(bytes) = mob.opaque_data(SPRAY_COOLDOWN) else {
        return;
    };
    let Some(value) = SprayCooldown::decode(&bytes, now) else {
        return;
    };
    let remaining = value.after_tick();
    if remaining == 0 {
        let _ = mob.set_opaque_data(SPRAY_COOLDOWN, &[]);
    } else {
        let _ = mob.set_opaque_data(SPRAY_COOLDOWN, &remaining.to_le_bytes());
    }
}

fn phase(mob: Entity<'_>, key: &str, now: i64, length: i64) -> Option<i64> {
    let elapsed = now.checked_sub(read_time(mob, key)?)?;
    (0..length).contains(&elapsed).then_some(elapsed)
}

fn play(world: World<'_>, mob: Entity<'_>, sound: &str) {
    if let Ok(fx) = effects::require() {
        fx.play_entity_sound(world, mob.id(), sound, SOUND_NEUTRAL, 1., 1.);
    }
}

fn valid_target(mob: Entity<'_>, target: i32) -> bool {
    const VALID: u32 = native_target_predicate::VALID | native_target_predicate::CAN_ATTACK;
    mob_ai::require_goal_control()
        .is_ok_and(|control| control.target_predicates(mob, target) & VALID == VALID)
}

fn irradiated_prey(target: Entity<'_>) -> bool {
    crate::mob_catalog::logical_entity_id(target) != "alexscaves:raycat"
        && effects::require().is_ok_and(|fx| fx.effect_instance(target, IRRADIATED).is_some())
}

fn current_target(world: World<'_>, mob: Entity<'_>, ai: MobAi) -> Option<i32> {
    let id = ai.target(mob)?;
    let retaliation = ai
        .last_hurt_by(mob)
        .is_some_and(|(attacker, _)| attacker == id);
    let hunting = !retaliation
        && entities::require()
            .is_ok_and(|entities| entities.with_entity(world, id, irradiated_prey) == Some(true));
    if valid_target(mob, id) && (retaliation || hunting) {
        Some(id)
    } else {
        let _ = ai.set_target(world, mob, None);
        None
    }
}

fn prey(world: World<'_>, mob: Entity<'_>, ai: MobAi) -> Option<i32> {
    let view = mob.view()?;
    let range = mob
        .attribute_value("minecraft:follow_range")?
        .clamp(1., 64.);
    let entities = entities::require().ok()?;
    entities
        .entities_in(
            world,
            view.position.map(|v| v - range),
            view.position.map(|v| v + range),
            mob.id(),
        )
        .into_iter()
        .filter(|&id| valid_target(mob, id))
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if !irradiated_prey(target) {
                        return None;
                    }
                    let other = target.view()?.position;
                    let distance = crate::dinosaur_breeding::distance(view.position, other);
                    if distance > range || ai.navigation_reaches(mob, other, 1.) != Some(true) {
                        return None;
                    }
                    Some((id, distance))
                })
                .flatten()
        })
        .min_by(|(a, da), (b, db)| da.total_cmp(db).then(a.cmp(b)))
        .map(|(id, _)| id)
}

#[derive(Default)]
struct Ram {
    pickup: Option<[u8; 16]>,
    check_for_mobs: i32,
    restored: bool,
}

fn cooperative_pickup(world: World<'_>, roach: Entity<'_>, target: Entity<'_>) -> Option<[u8; 16]> {
    let api = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let body = roach.body()?;
    let here = roach.view()?.position;
    let prey = target.view()?.position;
    let inflate = [30., 12., 30.];
    api.entities_matching(
        world,
        std::array::from_fn(|i| body.min[i] - inflate[i]),
        std::array::from_fn(|i| body.max[i] + inflate[i]),
        roach.id(),
        moddedmc_api::entities::ENTITY_NON_LIVING,
    )
    .into_iter()
    .filter_map(|id| {
        api.with_entity(world, id, |candidate| {
            if candidate.flags() & ENTITY_ALIVE == 0
                || candidate.is_enemy() != Some(true)
                || candidate.vehicle().is_some()
                || crate::mob_catalog::logical_entity_id(candidate) == ID
            {
                return None;
            }
            let at = candidate.view()?.position;
            let distance = crate::dinosaur_breeding::distance;
            if distance(at, prey) <= 5. {
                return None;
            }
            Some((id, distance(at, here), mobs.uuid(candidate)?))
        })
        .flatten()
    })
    .min_by(|(a, da, _), (b, db, _)| da.total_cmp(db).then(a.cmp(b)))
    .map(|(_, _, uuid)| uuid)
}

enum PickupStage {
    Carried,
    Approaching,
    Gone,
}

impl Ram {
    fn carrying_pickup(&self, world: World<'_>, roach: Entity<'_>) -> bool {
        let (Some(pickup), Ok(mobs)) = (self.pickup, mobs::require()) else {
            return false;
        };
        mobs.by_uuid(world, &pickup)
            .is_some_and(|id| mobs.passengers(roach).contains(&id))
    }

    fn release_pickup(&mut self, world: World<'_>, roach: Entity<'_>) -> bool {
        let Some(pickup) = self.pickup else {
            return true;
        };
        let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
            return false;
        };
        if let Some(id) = mobs.by_uuid(world, &pickup)
            && mobs.passengers(roach).contains(&id)
            && entities.with_entity(world, id, |enemy| {
                enemy.vehicle() != Some(roach.id()) || enemy.stop_riding()
            }) != Some(true)
        {
            return false;
        }
        if roach.opaque_data(CARGO).as_deref() == Some(pickup.as_slice())
            && !roach.set_opaque_data(CARGO, &[])
        {
            return false;
        }
        self.pickup = None;
        true
    }

    fn pickup_stage(&self, world: World<'_>, roach: Entity<'_>, ai: MobAi) -> PickupStage {
        let (Some(pickup), Ok(mobs), Ok(entities), Some(here)) = (
            self.pickup,
            mobs::require(),
            entities::require(),
            roach.view(),
        ) else {
            return PickupStage::Gone;
        };
        let Some(id) = mobs.by_uuid(world, &pickup) else {
            return PickupStage::Gone;
        };
        entities
            .with_entity(world, id, |enemy| {
                if enemy.vehicle() == Some(roach.id()) {
                    return PickupStage::Carried;
                }
                if enemy.vehicle().is_some() || enemy.flags() & ENTITY_ALIVE == 0 {
                    return PickupStage::Gone;
                }
                let (Some(other), Some(body)) = (enemy.view(), enemy.body()) else {
                    return PickupStage::Gone;
                };
                ai.walk_to(roach, other.position, 1.);
                ai.look_at(roach, other.position);
                let width = body.max[0] - body.min[0];
                if crate::dinosaur_breeding::distance(here.position, other.position) < 1.5 + width
                    && enemy.start_riding(roach.id(), true)
                {
                    // The saved native seat outlives the run-local chase state.
                    // Record only this goal's own rider, never an outside passenger.
                    if roach.set_opaque_data(CARGO, &pickup) {
                        enemy.hurt("minecraft:cactus", 1.);
                    } else {
                        enemy.stop_riding();
                    }
                }
                PickupStage::Approaching
            })
            .unwrap_or(PickupStage::Gone)
    }
}

impl StatefulGoal for Ram {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !self.restored {
            self.restored = true;
            self.pickup = mob
                .opaque_data(CARGO)
                .and_then(|bytes| bytes.try_into().ok());
        }
        // A reconstructed or stopped goal has no chase to carry a mob for.
        if !self.release_pickup(world, mob) {
            return false;
        }
        let Ok(ai) = mob_ai::require() else {
            return false;
        };
        current_target(world, mob, ai).is_some()
            || (world.random_int(20) == Some(0)
                && prey(world, mob, ai).is_some_and(|id| ai.set_target(world, mob, Some(id))))
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require()
            .ok()
            .and_then(|ai| current_target(world, mob, ai))
            .is_some()
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if self.pickup.is_some() {
            self.release_pickup(world, mob);
            self.check_for_mobs = 20;
        }
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(now), Some(view), Ok(ai), Ok(entities)) = (
            world.game_time(),
            mob.view(),
            mob_ai::require(),
            entities::require(),
        ) else {
            return;
        };
        let Some(id) = ai.target(mob) else {
            return;
        };
        let _ = entities.with_entity(world, id, |target| {
            let (Some(other), Some(body)) = (target.view(), target.body()) else {
                return;
            };
            self.check_for_mobs -= 1;
            if self.check_for_mobs < 0
                && let Some(delay) = world.random_int(100)
            {
                self.check_for_mobs = 120 + delay;
                // Do not exchange the tracked lease out from under a live passenger.
                if !self.carrying_pickup(world, mob)
                    && let Some(candidate) = cooperative_pickup(world, mob, target)
                {
                    self.pickup = Some(candidate);
                }
            }
            match self.pickup_stage(world, mob, ai) {
                PickupStage::Approaching => return,
                PickupStage::Gone => {
                    self.release_pickup(world, mob);
                }
                PickupStage::Carried => {}
            }
            ai.walk_to(mob, other.position, 1.);
            ai.look_at(mob, other.position);
            let width = body.max[0] - body.min[0];
            if crate::dinosaur_breeding::distance(view.position, other.position) >= 1.5 + width {
                return;
            }
            self.release_pickup(world, mob);
            if phase(mob, SPRAY, now, SPRAY_TICKS).is_some() {
                return;
            }
            if let Some(age) = phase(mob, RAM, now, RAM_TICKS) {
                if (9..15).contains(&age)
                    && let Some(damage) = mob.attribute_value("minecraft:attack_damage")
                {
                    play(world, mob, "alexscaves:gammaroach_attack");
                    let _ = target.hurt_by(mob.id(), "minecraft:mob_attack", damage as f32);
                }
            } else {
                let _ = write_time(mob, RAM, now);
            }
        });
    }
}

pub(crate) fn accepted_hit(world: World<'_>, mob: Entity<'_>) {
    let (Some(now), Ok(ai), Ok(entities), Ok(fx)) = (
        world.game_time(),
        mob_ai::require(),
        entities::require(),
        effects::require(),
    ) else {
        return;
    };
    let Some((id, _)) = ai.damage_source() else {
        return;
    };
    if mob.flags() & ENTITY_ALIVE == 0 || !valid_target(mob, id) {
        return;
    }
    let _ = entities.with_entity(world, id, |attacker| {
        if !attacker
            .view()
            .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
        {
            return;
        }
        let _ = ai.set_target(world, mob, Some(id));
        if phase(mob, RAM, now, RAM_TICKS).is_some()
            || phase(mob, SPRAY, now, SPRAY_TICKS).is_some()
            || !spray_available(mob, now)
            || fx.effect_instance(attacker, IRRADIATED).is_some()
        {
            return;
        }
        let Some(variable) = mob.combat_random_int(SPRAY_COOLDOWN_RANGE) else {
            return;
        };
        if write_time(mob, SPRAY, now) {
            if !mob.set_opaque_data(
                SPRAY_COOLDOWN,
                &(SPRAY_COOLDOWN_MIN + variable).to_le_bytes(),
            ) {
                let _ = mob.set_opaque_data(SPRAY, &[]);
                return;
            }
            play(world, mob, "alexscaves:gammaroach_spray");
        }
    });
}

const SPRAY_SENT: &str = "alexscaves:gammaroach_spray_sent";

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(now) = world.game_time() else {
        return;
    };
    tick_spray_cooldown(mob, now);
    let Some(started) = read_time(mob, SPRAY) else {
        return;
    };
    let Some(elapsed) = now.checked_sub(started) else {
        return;
    };
    if elapsed >= SPRAY_TICKS {
        let _ = mob.set_opaque_data(SPRAY, &[]);
        let _ = mob.set_opaque_data(SPRAY_SENT, &[]);
        return;
    }
    if elapsed < SPRAY_DELAY || read_time(mob, SPRAY_SENT) == Some(started) {
        return;
    }
    let (Some(view), Ok(fx)) = (mob.view(), effects::require()) else {
        return;
    };
    if write_time(mob, SPRAY_SENT, started) {
        let [x, y, z] = view.position;
        let _ = fx.spawn_registered_cloud(
            world,
            [x, y + f64::from(0.2_f32), z],
            IRRADIATED,
            &effects::RegisteredCloudSpec {
                color: 7853582,
                effect_ticks: 2000,
                lifetime: 200,
                radius: 2.3,
                wait: 10,
                reapply: 20,
                amplifier: 0,
            },
        );
    }
}

pub(crate) fn effect_allowed(effect: &str) -> bool {
    effect != IRRADIATED
}

pub(crate) fn feed(ctx: &mut UseMob<'_>) -> UseResult {
    #[derive(serde::Deserialize)]
    struct Held {
        id: String,
    }

    let (Some(mob), Some(player), Ok(ai), Ok(mobs)) =
        (ctx.mob, ctx.player, mob_ai::require(), mobs::require())
    else {
        return UseResult::Pass;
    };
    let spelunkie = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Held>(&bytes).ok())
        .is_some_and(|stack| stack.id == "alexscaves:spelunkie");
    if !spelunkie || ctx.stack.count() == 0 {
        return UseResult::Pass;
    }
    if ai.target(mob) != Some(player.id()) && mob.opaque_data(FED).is_some() {
        return UseResult::Fail;
    }
    if !mob.set_opaque_data(FED, &[1]) {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    ai.clear_retaliation(mob);
    let _ = ai.set_target(ctx.world, mob, None);
    ai.stop(mob);
    let _ = mobs.make_persistent(mob);
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::{SPRAY_COOLDOWN_MIN, SPRAY_COOLDOWN_RANGE, SprayCooldown};

    #[test]
    fn cooldown_is_a_loaded_countdown_not_a_world_deadline() {
        for initial in [
            SPRAY_COOLDOWN_MIN,
            SPRAY_COOLDOWN_MIN + SPRAY_COOLDOWN_RANGE - 1,
        ] {
            let bytes = initial.to_le_bytes();
            let same = SprayCooldown::decode(&bytes, 1_000_000).unwrap();
            assert_eq!(same, SprayCooldown::Loaded(initial));
            let next = same.after_tick().to_le_bytes();
            assert_eq!(
                SprayCooldown::decode(&next, 2_000_000),
                Some(SprayCooldown::Loaded(initial - 1))
            );
        }
        assert_eq!(SprayCooldown::Loaded(1).after_tick(), 0);
        assert_eq!(SprayCooldown::Loaded(0).after_tick(), 0);
    }

    #[test]
    fn legacy_deadline_migrates_once_without_double_counting_the_current_tick() {
        let old_deadline = 12_000_i64.to_le_bytes();
        let legacy = SprayCooldown::decode(&old_deadline, 2_001).unwrap();
        assert_eq!(legacy, SprayCooldown::Legacy(9_999));
        let current = legacy.after_tick().to_le_bytes();
        assert_eq!(
            SprayCooldown::decode(&current, 50_000)
                .unwrap()
                .after_tick(),
            9_998
        );
        assert_eq!(
            SprayCooldown::decode(&old_deadline, 12_001),
            Some(SprayCooldown::Legacy(0))
        );
        assert!(SprayCooldown::decode(&[0, 1, 2], 0).is_none());
        assert!(SprayCooldown::decode(&(-1_i32).to_le_bytes(), 0).is_none());
        assert!(SprayCooldown::decode(&34_000_i32.to_le_bytes(), 0).is_none());
        assert!(SprayCooldown::decode(&i64::MAX.to_le_bytes(), 0).is_none());
    }
}
