//! Mossback.java and MossbackItem.java (0.9.88).
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::{SOUND_NEUTRAL, SOUND_PLAYERS},
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityChange, EntityView, SET_MOTION, SET_YAW,
    },
    interaction::{UseItem, UseMob, UseResult},
    mob_ai::{MobAi, goal_phase, native_goal_kind},
};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, ENTITIES, MOB_HEALTH, MOBS, ai, eggs, flight};

pub const KIND: &str = "saintsdragons:mossback";
pub const FLOAT: u64 = 190;
const KEY: &str = "saintsdragons:mossback";
const GROW_TICKS: i32 = 24_000;
const TOXIN_TICKS: i32 = 200;
const TOXIN_RADIUS: f64 = 3.25;

const NAVIGATION_GOALS: [(u32, u8, f64); 2] = [
    (native_goal_kind::ESCAPE_DANGER, 1, 1.3),
    (native_goal_kind::WATER_AVOIDING_WANDER, 4, 0.8),
];

/// Mossback.registerGoals: use the native goal lifecycle and destination scoring.
pub fn register_navigation(
    ai: MobAi,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (goal, priority, speed) in NAVIGATION_GOALS {
        ai.add_navigation_goal(registry, KIND, goal, priority, speed)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
struct State {
    // Old saves stored both age and love here. The native animal now owns them.
    native_age: bool,
    age: i32,
    love: i32,
    thrown: bool,
    landed: i32,
}

impl State {
    fn baby(self) -> bool {
        self.age < 0
    }

    fn tick(&mut self) {
        self.landed = (self.landed - 1).max(0);
    }

    fn remember_age(&mut self, age: i32) {
        self.native_age = true;
        self.age = if age < 0 { -1 } else { 0 };
        self.love = 0;
    }
}

fn state(mob: Entity<'_>) -> State {
    mob.data(KEY)
        .and_then(|data| fastnbt::from_bytes(&data).ok())
        .unwrap_or(State {
            native_age: true,
            ..State::default()
        })
}

fn save(mob: Entity<'_>, state: State) -> bool {
    fastnbt::to_bytes(&state).is_ok_and(|bytes| mob.set_data(KEY, &bytes))
}

pub fn baby(mob: Entity<'_>) -> bool {
    let s = state(mob);
    if s.native_age {
        MOBS.get()
            .and_then(|mobs| mobs.age(mob))
            .map_or(s.baby(), |age| age < 0)
    } else {
        s.baby()
    }
}

fn age_attribute_values(baby: bool) -> [(&'static str, f64); 3] {
    [
        ("minecraft:max_health", if baby { 1.0 } else { 10.0 }),
        // Mossback.applyAgeAttributes resets base armor for both ages.
        ("minecraft:armor", 0.0),
        // The wolf carrier's native baby dimensions are already half size.
        ("minecraft:scale", 1.0),
    ]
}

fn age_attributes(mob: Entity<'_>, baby: bool, heal: bool) -> bool {
    let (Some(health), Some(mobs)) = (MOB_HEALTH.get(), MOBS.get()) else {
        return false;
    };
    let maximum = if baby { 1.0 } else { 10.0 };
    let Some((current, _)) = mobs.health(mob) else {
        return false;
    };
    age_attribute_values(baby)
        .into_iter()
        .all(|(id, value)| health.set_attribute(mob, id, value))
        && (!heal && current <= maximum
            || health.set(mob, if heal { maximum } else { current.min(maximum) }))
}

fn sync_age(mob: Entity<'_>, s: &mut State) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    if !s.native_age {
        // Preserve the remaining growth, cooldown and love from pre-native saves.
        if !mobs.set_age(mob, s.age)
            || !mobs.set_love_ticks(mob, if s.age == 0 { s.love.max(0) } else { 0 })
            || !age_attributes(mob, s.baby(), false)
        {
            return false;
        }
        s.remember_age(s.age);
        return save(mob, *s);
    }
    let Some(age) = mobs.age(mob) else {
        return false;
    };
    if s.baby() != (age < 0) {
        if !age_attributes(mob, age < 0, age >= 0) {
            return false;
        }
        s.remember_age(age);
        return save(mob, *s);
    }
    true
}

pub(crate) fn set_baby(mob: Entity<'_>) -> bool {
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    let mut s = state(mob);
    s.remember_age(-GROW_TICKS);
    mobs.set_age(mob, -GROW_TICKS) && age_attributes(mob, true, true) && save(mob, s)
}

/// Native BreedGoal creates the logical Mossback before inserting it in the world.
pub(crate) fn bred(_world: World<'_>, _parent: Entity<'_>, _mate: Entity<'_>, child: Entity<'_>) {
    set_baby(child);
}

fn random_unit() -> f64 {
    ai::random(1 << 24) as f64 / (1 << 24) as f64
}

#[derive(Clone, Copy)]
enum SoundCue {
    Toxin,
    Landed,
    Throw,
}

impl SoundCue {
    fn sound(self, original_assets: bool) -> (&'static str, u8) {
        match (self, original_assets) {
            (Self::Toxin, true) => ("saintsdragons:mossback_toxin", SOUND_NEUTRAL),
            (Self::Toxin, false) => ("minecraft:entity.puffer_fish.blow_up", SOUND_NEUTRAL),
            (Self::Landed, true) => ("saintsdragons:mossback_landed", SOUND_NEUTRAL),
            (Self::Landed, false) => ("minecraft:entity.generic.small_fall", SOUND_NEUTRAL),
            // MossbackItem.use plays this sound through the throwing player.
            (Self::Throw, _) => ("minecraft:entity.snowball.throw", SOUND_PLAYERS),
        }
    }
}

fn sound(world: World<'_>, at: [f64; 3], cue: SoundCue, volume: f32, pitch: f32) {
    if let Some(effects) = EFFECTS.get() {
        let (id, source) = cue.sound(cfg!(feature = "original-assets"));
        effects.play_sound(world, at, id, source, volume, pitch);
    }
}

/// Mossback.releaseToxin: inflate the collision box, affect every other living entity.
fn toxin(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(body), Some(view)) = (ENTITIES.get(), mob.body(), mob.view()) else {
        return;
    };
    let radius = [TOXIN_RADIUS, 1.4, TOXIN_RADIUS];
    let min = std::array::from_fn(|i| body.min[i] - radius[i]);
    let max = std::array::from_fn(|i| body.max[i] + radius[i]);
    for id in entities.entities_in(world, min, max, mob.id()) {
        entities.with_entity(world, id, |target| {
            if target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0) {
                target.add_effect("minecraft:poison", TOXIN_TICKS, 0, false, true);
                target.add_effect("minecraft:nausea", TOXIN_TICKS, 0, false, true);
                target.add_effect("minecraft:blindness", TOXIN_TICKS, 0, false, true);
            }
        });
    }
    if let Some(effects) = EFFECTS.get() {
        for _ in 0..36 {
            let angle = random_unit() * std::f64::consts::TAU;
            let speed = 0.035 + random_unit() * 0.085;
            let at = [
                view.position[0] + (random_unit() - 0.5) * 0.9,
                view.position[1] + 0.25 + random_unit() * 0.35,
                view.position[2] + (random_unit() - 0.5) * 0.9,
            ];
            let velocity = [
                angle.cos() * speed,
                0.025 + random_unit() * 0.055,
                angle.sin() * speed,
            ];
            if cfg!(feature = "original-assets") {
                effects.custom_particles(
                    world,
                    "saintsdragons:mossback_poison_fume",
                    at,
                    velocity,
                    1.0,
                    0,
                    32.0,
                );
            } else {
                effects.particles(world, "minecraft:sneeze", at, velocity, 1.0, 0);
            }
        }
    }
    sound(
        world,
        view.position,
        SoundCue::Toxin,
        0.9,
        0.9 + random_unit() as f32 * 0.18,
    );
}

pub fn hurt(damage_type: &str) -> bool {
    damage_type != "minecraft:fall"
}

/// Mossback.hurt releases toxin only after the native hit succeeds.
pub fn damage_accepted(world: World<'_>, mob: Entity<'_>, damage_type: &str, amount: f32) {
    if amount <= 0.0 {
        return;
    }
    let s = state(mob);
    // A thrown baby already released toxin before its synthetic lethal hit.
    if damage_type == "minecraft:generic_kill" && baby(mob) && s.landed > 0 {
        return;
    }
    toxin(world, mob);
    if mob.flags() & ENTITY_ALIVE != 0 {
        crate::audio::hurt(world, mob, KIND);
    }
}

/// Mossback.tick, including landing toxin and age attributes.
pub fn ambient(world: World<'_>, mob: Entity<'_>, view: EntityView) {
    let mut s = state(mob);
    if !sync_age(mob, &mut s) {
        return;
    }
    let before = s;
    s.tick();
    if s.thrown && view.on_ground {
        s.thrown = false;
        s.landed = 12;
        save(mob, s);
        if let Some(effects) = EFFECTS.get() {
            let mut at = view.position;
            at[1] += 0.15;
            effects.particles(world, "minecraft:poof", at, [0.18, 0.08, 0.18], 0.02, 8);
        }
        sound(
            world,
            view.position,
            SoundCue::Landed,
            0.7,
            0.95 + random_unit() as f32 * 0.12,
        );
        toxin(world, mob);
        if s.baby() {
            // The health setter refuses zero; use the host's lethal damage path.
            mob.hurt("minecraft:generic_kill", 1000.0);
            return;
        }
    }
    if s != before {
        save(mob, s);
    }
    mob.reset_fall_distance();
    if view.on_ground && view.motion[0].powi(2) + view.motion[2].powi(2) > 0.0001 {
        mob.change(&EntityChange {
            mask: SET_YAW,
            yaw: view.body_yaw,
            ..Default::default()
        });
    }
    let clip = if s.thrown {
        "thrown"
    } else if s.landed > 0 {
        "landed"
    } else if view.motion[0].hypot(view.motion[2]) > 0.035 {
        "walk"
    } else {
        "idle"
    };
    crate::visuals::tick_species(
        world,
        mob,
        if s.baby() {
            "baby_mossback"
        } else {
            "mossback"
        },
        view,
        clip,
    );
}

fn captured_stack(baby: bool) -> Vec<u8> {
    let mut stack = HashMap::from([("id", Value::String(KIND.into())), ("count", Value::Int(1))]);
    if baby {
        stack.insert(
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([("BabyMossback".into(), Value::Byte(1))])),
            )])),
        );
    }
    fastnbt::to_bytes(&stack).unwrap_or_default()
}

fn captured_baby(stack: &[u8]) -> bool {
    let Ok(Value::Compound(root)) = fastnbt::from_bytes::<Value>(stack) else {
        return false;
    };
    let Some(Value::Compound(components)) = root.get("components") else {
        return false;
    };
    let Some(Value::Compound(data)) = components.get("minecraft:custom_data") else {
        return false;
    };
    matches!(data.get("BabyMossback"), Some(Value::Byte(1)))
}

/// Mossback.mobInteract and Animal.mobInteract (pufferfish).
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Some(mobs)) = (click.mob, click.player, MOBS.get()) else {
        return UseResult::Pass;
    };
    let mut s = state(mob);
    if !sync_age(mob, &mut s) {
        return UseResult::Fail;
    }
    // The host can expose a positive raw count for an air stack (e.g. /item replace).
    // Like vanilla ItemStack.isEmpty, the saved item ID distinguishes an empty hand.
    let held = crate::taming::held_item(click);
    if held.is_none() {
        if click.give(&captured_stack(s.baby())) {
            crate::visuals::discard(click.world, mob);
            mob.discard();
            return UseResult::Success;
        }
        return UseResult::Fail;
    }
    if held.as_deref() != Some("minecraft:pufferfish") {
        // The wolf carrier would otherwise accept bones and become tamed.
        return UseResult::Fail;
    }
    if mobs.feed_breeding(mob, player, &mut click.stack) {
        sync_age(mob, &mut s);
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

/// MossbackItem.use: preserve the baby bit, launch from the player's eye.
pub fn throw_item(click: &mut UseItem<'_>) -> UseResult {
    let (Some(player), Some(entities)) = (click.player, ENTITIES.get()) else {
        return UseResult::Fail;
    };
    let Some(view) = player.view() else {
        return UseResult::Fail;
    };
    if click.stack.count() == 0 {
        return UseResult::Fail;
    }
    let baby = click.stack.read().is_some_and(|data| captured_baby(&data));
    let (sy, cy) = f64::from(click.yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(click.pitch).to_radians().sin_cos();
    let look = [-sy * cp, -sp, cy * cp];
    let mut at = std::array::from_fn(|i| view.position[i] + look[i] * 0.65);
    let Some(eye_height) = player.eye_height() else {
        return UseResult::Fail;
    };
    at[1] += eye_height - 0.25;
    let Some(id) = crate::roster::spawn(click.world, KIND, at) else {
        return UseResult::Fail;
    };
    let initialized = entities.with_entity(click.world, id, |mob| {
        if baby && !set_baby(mob) {
            mob.discard();
            return false;
        }
        let mut s = state(mob);
        s.thrown = true;
        let mut motion = look.map(|v| v * 1.25);
        motion[1] += 0.18;
        if !save(mob, s)
            || !mob.change(&EntityChange {
                mask: SET_MOTION | SET_YAW | moddedmc_api::entities::SET_ON_GROUND,
                motion,
                yaw: click.yaw,
                on_ground: false,
                ..Default::default()
            })
        {
            mob.discard();
            return false;
        }
        true
    }) == Some(true);
    if !initialized {
        return UseResult::Fail;
    }
    sound(
        click.world,
        view.position,
        SoundCue::Throw,
        0.6,
        0.85 + random_unit() as f32 * 0.25,
    );
    click.stack.shrink(1);
    UseResult::Success
}

/// The released FloatGoal. The other movement goals are native registrations.
pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(view) = mob.view() else {
        return false;
    };
    let s = state(mob);
    if s.thrown {
        return false;
    }
    let wet = eggs::water_at(world, flight::cell(view.position));
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => wet,
        goal_phase::TICK if ai::random(5) != 0 => {
            let mut motion = view.motion;
            motion[1] = motion[1].max(0.04);
            mob.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..Default::default()
            });
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_attributes_restore_unarmored_mossback() {
        for baby in [true, false] {
            let attributes = age_attribute_values(baby);
            let (_, armor) = attributes
                .into_iter()
                .find(|(id, _)| *id == "minecraft:armor")
                .expect("age changes must restore base armor");
            assert!(armor.abs() < f64::EPSILON);
        }
    }

    #[test]
    fn mossback_throw_uses_player_sound_channel() {
        for original_assets in [false, true] {
            assert_eq!(
                SoundCue::Throw.sound(original_assets),
                ("minecraft:entity.snowball.throw", SOUND_PLAYERS)
            );
            assert_eq!(SoundCue::Toxin.sound(original_assets).1, SOUND_NEUTRAL);
            assert_eq!(SoundCue::Landed.sound(original_assets).1, SOUND_NEUTRAL);
        }
    }

    #[test]
    fn mossback_navigation_matches_released_goal_priorities_and_speeds() {
        assert_eq!(
            NAVIGATION_GOALS,
            [
                (native_goal_kind::ESCAPE_DANGER, 1, 1.3),
                (native_goal_kind::WATER_AVOIDING_WANDER, 4, 0.8),
            ]
        );
        // Old saves may still carry the obsolete custom panic timer.
        let old = fastnbt::to_bytes(&HashMap::from([("panic", 100), ("landed", 12)])).unwrap();
        let state: State = fastnbt::from_bytes(&old).unwrap();
        assert_eq!(state.landed, 12);
    }

    #[test]
    fn captured_age_round_trip_and_native_growth() {
        assert!(captured_baby(&captured_stack(true)));
        assert!(!captured_baby(&captured_stack(false)));
        let mut s = State {
            age: -1,
            landed: 12,
            ..State::default()
        };
        s.remember_age(-1);
        s.tick();
        assert!(s.baby());
        assert_eq!(s.landed, 11);
        s.remember_age(0);
        assert!(!s.baby());
    }

    #[test]
    fn legacy_age_and_love_migrate_without_replaying_courtship() {
        let old = fastnbt::to_bytes(&HashMap::from([
            ("age", -12000),
            ("love", 0),
            ("courtship", 40),
        ]))
        .unwrap();
        let mut s: State = fastnbt::from_bytes(&old).unwrap();
        assert!(!s.native_age);
        assert_eq!(s.age, -12000);
        s.remember_age(s.age);
        let s: State = fastnbt::from_bytes(&fastnbt::to_bytes(&s).unwrap()).unwrap();
        assert!(s.native_age);
        assert!(s.baby());
        assert_eq!(s.love, 0);
    }
}
