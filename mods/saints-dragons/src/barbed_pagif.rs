//! BarbedPagif and PagifAttackGoal, Saint's Dragons 1.0.0c.

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_NON_LIVING, Entity},
    equipment::SpawnRandom,
    mob_ai::{
        self, Goal, GoalControl, NativeGoal, StatefulGoal, goal_control,
        native_target_predicate as predicate,
    },
    mobs::{self, MobKill, MobsExtension},
};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, ENTITIES, EQUIPMENT, FISH_BUCKETS, MOB_AI, MOBS, visuals};

pub(crate) const KIND: &str = "saintsdragons:barbed_pagif";
pub(crate) const BUCKET: &str = "saintsdragons:bucket_of_pagif";

const VARIANT_DATA: &str = "saintsdragons:pagif_variant";
const HUNT_DATA: &str = "saintsdragons:pagif_hunt";
const FED_TICKS: i64 = 2400;

static CONTROL: OnceLock<GoalControl> = OnceLock::new();

#[derive(Default, Serialize, Deserialize)]
struct Variant {
    #[serde(rename = "PagifVariant", default)]
    value: i32,
}

#[derive(Default, Serialize, Deserialize)]
struct Hunt {
    #[serde(rename = "NextHunt", default)]
    next: i64,
}

#[derive(Deserialize)]
struct BucketOrigin {
    #[serde(rename = "FromBucket")]
    from_bucket: bool,
}

fn read<T: serde::de::DeserializeOwned>(mob: Entity<'_>, key: &str) -> Option<T> {
    fastnbt::from_bytes(&mob.data(key)?).ok()
}

fn save<T: Serialize>(mob: Entity<'_>, key: &str, value: &T) -> bool {
    fastnbt::to_bytes(value).is_ok_and(|bytes| mob.set_data(key, &bytes))
}

fn variant_index(value: i32) -> usize {
    value.clamp(0, 2) as usize
}

pub(crate) fn texture(mob: Entity<'_>) -> &'static str {
    let variant = read::<Variant>(mob, VARIANT_DATA).unwrap_or_default();
    ["temprate", "warm", "warm_2"][variant_index(variant.value)]
}

fn restored(mob: Entity<'_>) {
    if let Some(mut variant) = read::<Variant>(mob, VARIANT_DATA) {
        variant.value = variant.value.clamp(0, 2);
        save(mob, VARIANT_DATA, &variant);
    }
    visuals::invalidate_appearance(mob.id());
}

fn spawned(world: World<'_>, mob: Entity<'_>, _reason: u32, mut random: SpawnRandom<'_>) {
    if read::<Variant>(mob, VARIANT_DATA).is_some() {
        return;
    }
    let Some(view) = mob.view() else {
        return;
    };
    let [x, y, z] = view.position.map(|v| v.floor() as i32);
    let Some(warm) =
        world.in_seeded_biome_or_raw(Pos { x, y, z }, "#saintsdragons:barbed_pagif_warm")
    else {
        return;
    };

    let value = if warm {
        1 + random.below(2).unwrap_or_default() as i32
    } else {
        0
    };
    save(mob, VARIANT_DATA, &Variant { value });
    visuals::invalidate_appearance(mob.id());
}

pub(crate) fn room_for_natural_spawn(world: World<'_>, pos: Pos) -> bool {
    let (Some(entities), Some(mobs), Ok(storage)) =
        (ENTITIES.get(), MOBS.get(), mobs::require_storage())
    else {
        return false;
    };

    // new AABB(pos).inflate(64), including the block's upper faces.
    let origin = [pos.x, pos.y, pos.z].map(f64::from);
    let ids = entities.entities_matching(
        world,
        origin.map(|v| v - 64.0),
        origin.map(|v| v + 65.0),
        -1,
        ENTITY_NON_LIVING,
    );

    let mut count = 0;
    for id in ids {
        let counts = entities.with_entity(world, id, |other| {
            if mobs.kind(other) != Some(KIND) {
                return false;
            }
            // An unreadable matching fish must not silently bypass the cap.
            !storage
                .save(other)
                .and_then(|bytes| fastnbt::from_bytes::<BucketOrigin>(&bytes).ok())
                .is_some_and(|origin| origin.from_bucket)
        });
        if counts == Some(true) {
            count += 1;
            if count >= 2 {
                return false;
            }
        }
    }
    true
}

fn vanilla_prey(kind: &str, logical: Option<&str>) -> bool {
    logical.is_none()
        && matches!(
            kind,
            "cod" | "minecraft:cod" | "pufferfish" | "minecraft:pufferfish"
        )
}

fn prey(target: Entity<'_>) -> bool {
    MOBS.get()
        .is_some_and(|mobs| vanilla_prey(target.type_id(), mobs.kind(target)))
}

fn wet(entity: Entity<'_>) -> bool {
    entity.water_contact().is_some_and(|(water, _, _)| water)
}

fn can_hunt(now: i64, next: i64, is_prey: bool, in_water: bool) -> bool {
    is_prey && in_water && now >= next
}

fn hunt_filter(world: World<'_>, mob: Entity<'_>, candidate: Entity<'_>, _reason: u32) -> bool {
    if !prey(candidate) || !wet(candidate) {
        return false;
    }

    let Some(now) = world.game_time() else {
        return false;
    };
    let next = read::<Hunt>(mob, HUNT_DATA).unwrap_or_default().next;
    can_hunt(now, next, true, true)
}

struct PreyKill;

impl MobKill for PreyKill {
    fn on_kill(world: World<'_>, killer: Entity<'_>, victim: Entity<'_>) -> bool {
        if prey(victim)
            && let Some(now) = world.game_time()
        {
            save(
                killer,
                HUNT_DATA,
                &Hunt {
                    next: now.saturating_add(FED_TICKS),
                },
            );
        }
        // The release leaves the victim's ordinary loot intact.
        false
    }
}

fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.append_death(mob, "saintsdragons:gameplay/barbed_pagif_death");
    }
    clear_action(mob.id());
    visuals::death(world, mob);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strike {
    Bite,
    Wrangle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Timing {
    reach: f64,
    hit: i32,
    duration: i32,
    cooldown: i32,
}

impl Strike {
    const fn timing(self) -> Timing {
        match self {
            Self::Bite => Timing {
                reach: 2.75,
                hit: 3,
                duration: 5,
                cooldown: 22,
            },
            Self::Wrangle => Timing {
                reach: 1.5,
                hit: 12,
                duration: 15,
                cooldown: 40,
            },
        }
    }

    const fn clip(self) -> &'static str {
        match self {
            Self::Bite => "bite",
            Self::Wrangle => "wrangle",
        }
    }

    const fn sound(self) -> &'static str {
        match self {
            Self::Bite => "saintsdragons:barbed_pagif_bite",
            Self::Wrangle => "saintsdragons:barbed_pagif_water_attack",
        }
    }
}

fn select_strike(is_prey: bool, fish: [f64; 2], victim: [f64; 2]) -> Strike {
    if !is_prey && (victim[0] > fish[0] || victim[1] > fish[1]) {
        Strike::Wrangle
    } else {
        Strike::Bite
    }
}

fn squared_distance_to_box(point: [f64; 3], min: [f64; 3], max: [f64; 3]) -> f64 {
    (0..3)
        .map(|i| {
            let d = point[i] - point[i].clamp(min[i], max[i]);
            d * d
        })
        .sum()
}

fn in_reach(strike: Strike, eye: [f64; 3], min: [f64; 3], max: [f64; 3], visible: bool) -> bool {
    visible && squared_distance_to_box(eye, min, max) <= strike.timing().reach.powi(2)
}

// Only transient action information is shared with the presentation goal.
// Elapsed attack time and cooldown remain private to the selector instance.
static ACTIONS: Mutex<BTreeMap<i32, Strike>> = Mutex::new(BTreeMap::new());

fn action(id: i32) -> Option<Strike> {
    ACTIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&id)
        .copied()
}

fn clear_action(id: i32) {
    ACTIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id);
}

pub(crate) fn hurt(world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE != 0
        && MOBS
            .get()
            .and_then(|m| m.health(mob))
            .is_some_and(|(hp, _)| hp > 0.0)
        && action(mob.id()).is_none()
    {
        visuals::hurt_reaction(world, mob, KIND);
    }
}

#[derive(Default)]
struct Combat {
    victim: Option<i32>,
    next_path: i32,
    next_attack: i32,
    attack: Option<Strike>,
    elapsed: i32,
    displayed: Option<i32>,
}

impl Combat {
    fn clear(&mut self) {
        self.attack = None;
        if let Some(id) = self.displayed.take() {
            clear_action(id);
        }
    }

    fn target(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
        if !wet(mob) {
            return None;
        }
        let id = MOB_AI.get()?.target(mob)?;
        let flags = CONTROL.get()?.target_predicates(mob, id);
        if flags & predicate::CAN_ATTACK == 0 {
            return None;
        }
        ENTITIES.get()?.with_entity(world, id, |target| {
            (target.flags() & ENTITY_ALIVE != 0 && wet(target)).then_some(id)
        })?
    }
}

impl Drop for Combat {
    fn drop(&mut self) {
        self.clear();
    }
}

impl StatefulGoal for Combat {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        Self::target(world, mob).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.victim.is_some() && Self::target(world, mob) == self.victim
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.victim = Self::target(world, mob);
        self.next_path = 0;
    }

    fn stop(&mut self, _world: World<'_>, mob: Entity<'_>) {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        self.clear();
        self.victim = None;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        if !self.should_continue(world, mob) {
            return;
        }
        let (Some(id), Some(ai), Some(entities), Some(view), Some(body), Some(age)) = (
            self.victim,
            MOB_AI.get(),
            ENTITIES.get(),
            mob.view(),
            mob.body(),
            mob.age(),
        ) else {
            return;
        };
        let Some(eye_height) = mob.eye_height() else {
            return;
        };
        let mut eye = view.position;
        eye[1] += eye_height;

        let Some(Some((pos, center, bounds, is_prey, visible))) =
            entities.with_entity(world, id, |target| {
                let position = target.view()?.position;
                let mut center = position;
                center[1] += target.eye_height()?;
                Some((
                    position,
                    center,
                    target.body()?,
                    prey(target),
                    ai.can_see(mob, target),
                ))
            })
        else {
            return;
        };

        ai.look_at(mob, center);

        if let Some(strike) = self.attack {
            self.elapsed += 1;
            let timing = strike.timing();

            if self.elapsed == timing.hit
                && in_reach(strike, eye, bounds.min, bounds.max, visible)
                && let Some(damage) = mob.attribute_value("minecraft:attack_damage")
                && ai.attack(world, mob, id, damage as f32)
                && strike == Strike::Wrangle
                && let Some(mobs) = MOBS.get()
            {
                // The host negates this direction before apply_knockback.
                let direction = [pos[0] - view.position[0], pos[2] - view.position[2]];
                entities.with_entity(world, id, |target| {
                    mobs.projectile_knockback(target, 0.9, direction, None);
                });
            }

            if self.elapsed >= timing.duration {
                self.clear();
            }
            return;
        }

        let strike = select_strike(
            is_prey,
            [body.max[0] - body.min[0], body.max[1] - body.min[1]],
            [bounds.max[0] - bounds.min[0], bounds.max[1] - bounds.min[1]],
        );

        if in_reach(strike, eye, bounds.min, bounds.max, visible) {
            ai.stop(mob);
            if age < self.next_attack {
                return;
            }
            self.attack = Some(strike);
            self.elapsed = 0;
            self.next_attack = age.saturating_add(strike.timing().cooldown);

            if cfg!(feature = "original-assets") {
                ACTIONS
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(mob.id(), strike);
                self.displayed = Some(mob.id());
                crate::audio::play(world, mob, strike.sound(), 1.0, 1.0);
            }
        } else if age >= self.next_path {
            self.next_path = age.saturating_add(8);
            ai.walk_to(mob, pos, 1.65);
        }
    }
}

#[derive(Default)]
struct Tempt {
    player: Option<i32>,
    cooldown: i32,
}

impl StatefulGoal for Tempt {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !wet(mob) {
            return false;
        }
        let (Some(ai), Some(entities), Some(mobs), Some(equipment), Some(view)) = (
            MOB_AI.get(),
            ENTITIES.get(),
            MOBS.get(),
            EQUIPMENT.get(),
            mob.view(),
        ) else {
            return false;
        };

        if let Some(id) = ai.target(mob)
            && entities.with_entity(world, id, prey) != Some(true)
        {
            return false;
        }

        if self.cooldown > 0 {
            self.cooldown -= 1;
            return false;
        }

        // Use the carrier's native temptation range.
        let Some(range) = mob.attribute_value("minecraft:tempt_range") else {
            return false;
        };

        self.player = entities
            .players(world)
            .into_iter()
            .filter_map(|id| {
                entities.with_entity(world, id, |player| {
                    if player.flags() & ENTITY_ALIVE == 0 || mobs.game_mode(player) == Some(3) {
                        return None;
                    }
                    let position = player.view()?.position;
                    let distance: f64 = (0..3)
                        .map(|i| (position[i] - view.position[i]).powi(2))
                        .sum();

                    if distance > range * range {
                        return None;
                    }
                    [true, false]
                        .into_iter()
                        .any(|main| {
                            equipment.living_held_item(player, main).as_deref()
                                == Some("minecraft:pufferfish")
                        })
                        .then_some((id, distance))
                })?
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);

        self.player.is_some()
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(ai), Some(entities), Some(view)) =
            (self.player, MOB_AI.get(), ENTITIES.get(), mob.view())
        else {
            return;
        };
        entities.with_entity(world, id, |player| {
            let Some(target) = player.view() else {
                return;
            };
            let mut look = target.position;
            look[1] += player.eye_height().unwrap_or_default();
            ai.look_at(mob, look);
            let distance: f64 = (0..3)
                .map(|i| (target.position[i] - view.position[i]).powi(2))
                .sum();
            if distance < 2.5_f64.powi(2) {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, target.position, 1.25);
            }
        });
    }

    fn stop(&mut self, _world: World<'_>, mob: Entity<'_>) {
        self.player = None;
        // Native TemptGoal.stop uses to_goal_ticks(100).
        self.cooldown = 50;
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
    }
}

fn movement_speed(previous: f32, distance: f32, valid: bool) -> f32 {
    if valid {
        previous + 0.4 * (distance - previous)
    } else {
        0.0
    }
}

#[derive(Default)]
struct Presentation {
    speed: f32,
}

impl StatefulGoal for Presentation {
    fn can_start(&mut self, _world: World<'_>, _mob: Entity<'_>) -> bool {
        true
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let Some(view) = mob.view() else {
            return;
        };
        let distance = mob.previous_position().map_or(0.0, |old| {
            (0..3)
                .map(|i| (view.position[i] - old[i]).powi(2))
                .sum::<f64>()
                .sqrt() as f32
        });
        self.speed = movement_speed(
            self.speed,
            distance,
            wet(mob) && mob.age().is_some_and(|age| age > 1),
        );

        let movement = if self.speed > 0.02 { "move" } else { "idle" };
        let strike = action(mob.id()).map(Strike::clip);
        visuals::tick_species_layered(
            world,
            mob,
            "barbed_pagif",
            view,
            movement,
            Some(visuals::AnimationLayers {
                movement: Some(movement),
                action: strike,
                ..Default::default()
            }),
        );
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_fish_buckets()?.require_preserved_data()?;
    mobs::require_storage()?;
    mobs::require()?.require_extension(MobsExtension::ProjectileImpactActions)?;
    moddedmc_api::equipment::require()?.require_living_hands()?;
    mob_ai::require_goals()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_target_veto()?.require_active_filter()?;
    mob_ai::require_aquatic_steering()?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::VanillaGoals)?;
    let _ = CONTROL.set(mob_ai::require_goal_control()?);
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let ai = MOB_AI.get().ok_or(missing)?;
    let mobs = MOBS.get().ok_or(missing)?;
    let buckets = FISH_BUCKETS.get().ok_or(missing)?;

    mobs.on_spawn_context(reg, KIND, spawned)?;
    mobs.on_death(reg, KIND, death)?;
    mobs::require_loot()
        .map_err(|_| missing)?
        .on_kill::<PreyKill>(reg, KIND)?;

    buckets.bind(reg, BUCKET, KIND)?;
    buckets.preserve_data(reg, BUCKET, VARIANT_DATA, restored)?;

    ai.replace_goals(reg, KIND)?;

    // The pinned host multiplies its aquatic speed parameter by 0.4.
    // Match the release's 0.12 cruise factor before steering differences.
    mob_ai::require_aquatic_steering()
        .map_err(|_| missing)?
        .register(reg, KIND, 0.12 / 0.4, 12.0, false)?;

    let native = mob_ai::require_goals().map_err(|_| missing)?;
    native.add(
        reg,
        KIND,
        0,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;

    // One nearest-candidate search across both prey species.
    mob_ai::require_target_veto()
        .map_err(|_| missing)?
        .register_active_filter(reg, KIND, hunt_filter)?;
    native.add(
        reg,
        KIND,
        1,
        NativeGoal::UntamedTarget {
            target: "",
            check_visibility: true,
        },
    )?;

    let goals = mob_ai::require_stateful_goals().map_err(|_| missing)?;
    goals.add::<Tempt>(
        reg,
        &Goal {
            kind: KIND,
            key: 1,
            priority: 0,
            controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
        },
    )?;
    goals.add::<Combat>(
        reg,
        &Goal {
            kind: KIND,
            key: 2,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.add_random_swimming(reg, KIND, 3, 1.0, 30)?;

    if cfg!(feature = "original-assets") {
        ENTITIES.get().ok_or(missing)?.on_damage_accepted(
            reg,
            KIND,
            crate::combat::damage_accepted,
        )?;
        EFFECTS.get().ok_or(missing)?.mob_sounds(
            reg,
            KIND,
            "",
            "saintsdragons:barbed_pagif_hurt",
            "saintsdragons:barbed_pagif_die",
            "",
        )?;
        goals.add::<Presentation>(
            reg,
            &Goal {
                kind: KIND,
                key: 3,
                priority: 4,
                controls: 0,
            },
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_are_clamped() {
        assert_eq!(variant_index(-9), 0);
        assert_eq!(variant_index(0), 0);
        assert_eq!(variant_index(1), 1);
        assert_eq!(variant_index(2), 2);
        assert_eq!(variant_index(99), 2);
    }

    #[test]
    fn bucket_compound_excludes_hunt_deadline() {
        let bytes = fastnbt::to_bytes(&Variant { value: 2 }).unwrap();
        let tag: std::collections::HashMap<String, fastnbt::Value> =
            fastnbt::from_bytes(&bytes).unwrap();

        assert_eq!(tag.get("PagifVariant"), Some(&fastnbt::Value::Int(2)));
        assert!(!tag.contains_key("NextHunt"));

        let hunt = fastnbt::to_bytes(&Hunt { next: 3200 }).unwrap();
        let restored: Hunt = fastnbt::from_bytes(&hunt).unwrap();
        assert_eq!(restored.next, 3200);
    }

    #[test]
    fn logical_cod_carriers_are_not_vanilla_prey() {
        assert!(vanilla_prey("cod", None));
        assert!(vanilla_prey("minecraft:pufferfish", None));
        assert!(!vanilla_prey("cod", Some("saintsdragons:moop")));
        assert!(!vanilla_prey("cod", Some(KIND)));
        assert!(!vanilla_prey("minecraft:salmon", None));
    }

    #[test]
    fn hunt_deadline_is_inclusive() {
        let next = 800 + FED_TICKS;
        assert!(!can_hunt(3199, next, true, true));
        assert!(can_hunt(3200, next, true, true));
        assert!(!can_hunt(3200, next, false, true));
        assert!(!can_hunt(3200, next, true, false));
    }

    #[test]
    fn larger_non_prey_trigger_wrangle() {
        let fish = [0.85, 0.45];
        assert_eq!(select_strike(false, fish, fish), Strike::Bite);
        assert_eq!(select_strike(false, fish, [0.86, 0.1]), Strike::Wrangle);
        assert_eq!(select_strike(false, fish, [0.1, 0.46]), Strike::Wrangle);
        assert_eq!(select_strike(true, fish, [2.0, 2.0]), Strike::Bite);
    }

    #[test]
    fn reach_is_eye_to_box_and_requires_visibility() {
        let eye = [0.0, 1.0, 0.0];
        let max = [4.0, 2.0, 1.0];

        assert!(in_reach(Strike::Bite, eye, [2.75, 0.0, -1.0], max, true));
        assert!(!in_reach(Strike::Bite, eye, [2.751, 0.0, -1.0], max, true));
        assert!(!in_reach(Strike::Bite, eye, [1.0, 0.0, -1.0], max, false));
        assert!(in_reach(Strike::Wrangle, eye, [1.5, 0.0, -1.0], max, true));
        assert!(!in_reach(
            Strike::Wrangle,
            eye,
            [1.51, 0.0, -1.0],
            max,
            true
        ));
    }

    #[test]
    fn release_strike_timing() {
        let bite = Strike::Bite.timing();
        let wrangle = Strike::Wrangle.timing();
        assert_eq!((bite.hit, bite.duration, bite.cooldown), (3, 5, 22));
        assert_eq!(
            (wrangle.hit, wrangle.duration, wrangle.cooldown),
            (12, 15, 40)
        );
    }

    #[test]
    fn movement_uses_smoothed_three_dimensional_distance() {
        let first = movement_speed(0.0, 0.04, true);
        assert!(first <= 0.02);
        let second = movement_speed(first, 0.04, true);
        assert!(second > 0.02);
        assert_eq!(movement_speed(second, 0.04, false), 0.0);
    }
}
