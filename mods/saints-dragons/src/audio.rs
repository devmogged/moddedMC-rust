use moddedmc_api::{
    content::World,
    effects::{ParticleOption, SOUND_NEUTRAL},
    entities::{Entity, EntityView},
};

use crate::{CINDERVANE, EFFECTS, MOBS};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

fn event(stock: &'static str, original: &'static str) -> &'static str {
    if cfg!(feature = "original-assets") {
        original
    } else {
        stock
    }
}

fn vocal(kind: &str, death: bool) -> Option<(&'static str, f32, f32)> {
    let (hurt, die, hurt_volume, death_volume, death_pitch) = match kind {
        "saintsdragons:raevyx" => (
            "saintsdragons:raevyx_hurt",
            "saintsdragons:raevyx_die",
            1.2,
            1.5,
            0.95,
        ),
        "saintsdragons:stegonaut" => (
            "saintsdragons:stegonaut_hurt",
            "saintsdragons:stegonaut_die",
            1.2,
            1.2,
            1.0,
        ),
        "saintsdragons:varasuchus" => (
            "saintsdragons:varasuchus_hurt",
            "saintsdragons:varasuchus_die",
            1.2,
            1.35,
            0.9,
        ),
        "saintsdragons:ignivorus" => (
            "saintsdragons:ignivorus_hurt",
            "saintsdragons:ignivorus_die",
            1.2,
            1.8,
            0.9,
        ),
        "saintsdragons:volitans" => (
            "saintsdragons:volitans_hurt",
            "saintsdragons:volitans_die",
            1.3,
            1.6,
            1.0,
        ),
        "saintsdragons:nulljaw" => (
            "saintsdragons:nulljaw_hurt",
            "saintsdragons:nulljaw_die",
            1.2,
            1.2,
            1.0,
        ),
        "saintsdragons:atroxiia" => (
            "saintsdragons:atroxiia_hurt",
            "saintsdragons:atroxiia_die",
            1.2,
            1.5,
            1.0,
        ),
        "saintsdragons:latcher" | "saintsdragons:winged" | "saintsdragons:whettled" => (
            "saintsdragons:draconian_swarm_hurt",
            "saintsdragons:draconian_swarm_death",
            1.0,
            1.0,
            1.0,
        ),
        "saintsdragons:mossback" => (
            "saintsdragons:mossback_hurt",
            "saintsdragons:mossback_die",
            1.0,
            1.0,
            1.0,
        ),
        // Moop extends AbstractFish without overriding LivingEntity's hurt/death sounds.
        "saintsdragons:moop" => (
            "minecraft:entity.generic.hurt",
            "minecraft:entity.generic.death",
            1.0,
            1.0,
            1.0,
        ),
        _ => return None,
    };
    Some(if death {
        (die, death_volume, death_pitch)
    } else {
        (hurt, hurt_volume, 1.0)
    })
}

pub fn hurt(world: World<'_>, dragon: Entity<'_>, kind: &str) {
    if kind == "saintsdragons:nulljaw" {
        let now = moddedmc_api::tick_count();
        let ready = {
            let mut all = AUDIO.lock().unwrap_or_else(PoisonError::into_inner);
            let state = all.get_or_insert_default().entry(dragon.id()).or_default();
            state.last = now;
            state.try_nulljaw_hurt(now)
        };
        if !ready {
            return;
        }
        crate::visuals::hurt_reaction(world, dragon, kind);
    }
    if kind == "saintsdragons:raevyx" {
        let now = moddedmc_api::tick_count();
        let mounted = MOBS.get().is_some_and(|m| !m.passengers(dragon).is_empty());
        let ready = {
            let mut all = AUDIO.lock().unwrap_or_else(PoisonError::into_inner);
            let state = all.get_or_insert_default().entry(dragon.id()).or_default();
            state.last = now;
            state.try_raevyx_hurt(now, mounted)
        };
        if !ready {
            return;
        }
        crate::visuals::hurt_reaction(world, dragon, kind);
    }
    let sound = if kind == CINDERVANE {
        Some((
            event("entity.ender_dragon.hurt", "saintsdragons:cindervane_hurt"),
            if cfg!(feature = "original-assets") {
                1.2
            } else {
                0.65
            },
            if cfg!(feature = "original-assets") {
                0.95 + random_float() * 0.1
            } else {
                1.2
            },
        ))
    } else if cfg!(feature = "original-assets") {
        vocal(kind, false).map(|(id, volume, pitch)| {
            (
                id,
                volume,
                if kind
                    .strip_prefix("saintsdragons:")
                    .and_then(ambient_profile)
                    .is_some()
                {
                    0.95 + random_float() * 0.1
                } else {
                    pitch
                },
            )
        })
    } else {
        None
    };
    if let Some((sound, volume, pitch)) = sound {
        if cfg!(feature = "original-assets")
            && kind
                .strip_prefix("saintsdragons:")
                .and_then(ambient_profile)
                .is_some()
        {
            if kind == "saintsdragons:nulljaw" {
                // HurtAbility uses a direct sound lease, not the vocal profile.
                moving_for(world, dragon, sound, volume, pitch, 44);
            } else {
                moving(world, dragon, sound, volume, pitch);
            }
        } else {
            play(world, dragon, sound, volume, pitch);
        }
    }
}

pub fn eat(world: World<'_>, dragon: Entity<'_>, food: &str) {
    let name = MOBS
        .get()
        .and_then(|mobs| mobs.kind(dragon))
        .and_then(|kind| kind.strip_prefix("saintsdragons:"));
    if name == Some("nulljaw") {
        nulljaw_eat(world, dragon);
        return;
    }
    if name == Some("stegonaut") {
        // The released interaction handler triggers the eat clip and moving sound,
        // without spawning the food-drop hunting particles.
        crate::visuals::interaction_eat(world, dragon, "stegonaut");
    }
    // DragonHuntAndEatBehaviour.spawnEatingParticles: use the actual food's texture.
    if name != Some("stegonaut")
        && let (Some(effects), Some(view), Some(body)) =
            (EFFECTS.get(), dragon.view(), dragon.body())
    {
        let [x, _, z] = view.position;
        let [min_x, min_y, min_z] = body.min;
        let [max_x, max_y, max_z] = body.max;
        let height = max_y - min_y;
        let horizontal = ((max_x - min_x).min(max_z - min_z) * 0.35).max(0.15);
        let vertical = (height * 0.25).max(0.15);
        effects.particles_with_options(
            world,
            "minecraft:item",
            [x, min_y + height * 0.65, z],
            [horizontal, vertical, horizontal],
            0.08,
            12,
            ParticleOption::Item(food),
            None,
        );
    }
    if cfg!(feature = "original-assets")
        && let Some(name) = name
        && ambient_profile(name).is_some()
    {
        let pitch = if name != "atroxiia" && crate::eggs::is_juvenile(dragon) {
            1.6
        } else {
            1.0
        };
        moving(
            world,
            dragon,
            &format!("saintsdragons:{name}_eat"),
            1.0,
            pitch,
        );
    } else {
        play(world, dragon, "entity.generic.eat", 0.9, 0.8);
    }
}

pub(crate) fn nulljaw_eat(world: World<'_>, dragon: Entity<'_>) {
    crate::visuals::interaction_eat(world, dragon, "nulljaw");
    if cfg!(feature = "original-assets") {
        // Nulljaw.playEatMovingSound uses 22 ticks, not the vocal profile's 51.
        moving_for(world, dragon, "saintsdragons:nulljaw_eat", 1.0, 1.0, 22);
    } else {
        play(world, dragon, "entity.generic.eat", 0.9, 0.8);
    }
}

pub fn death(world: World<'_>, dragon: Entity<'_>) {
    forget(dragon.id());
    let Some(kind) = MOBS.get().and_then(|mobs| mobs.kind(dragon)) else {
        return;
    };
    if kind == "saintsdragons:raevyx"
        && cfg!(feature = "original-assets")
        && let Some(effects) = EFFECTS.get()
    {
        effects.stop_entity_audio(world, dragon.id(), RAEVYX_DIVE_LOOP);
    }
    if kind == "saintsdragons:raevyx" && crate::eggs::is_juvenile(dragon) {
        return;
    }
    let sound = if kind == CINDERVANE {
        Some((
            event("entity.ender_dragon.death", "saintsdragons:cindervane_die"),
            if cfg!(feature = "original-assets") {
                1.5
            } else {
                0.65
            },
            if cfg!(feature = "original-assets") {
                1.0
            } else {
                1.2
            },
        ))
    } else if cfg!(feature = "original-assets") {
        vocal(kind, true).map(|(id, volume, pitch)| {
            let pitch = if kind == "saintsdragons:raevyx" {
                raevyx_death_pitch(random_float())
            } else if kind == "saintsdragons:varasuchus" {
                varasuchus_death_pitch(pitch, random_float())
            } else {
                pitch
            };
            (id, volume, pitch)
        })
    } else {
        None
    };
    if let Some((sound, volume, pitch)) = sound {
        play(world, dragon, sound, volume, pitch);
    }
}

pub fn volley(world: World<'_>, dragon: Entity<'_>) {
    if !cfg!(feature = "original-assets") {
        play(world, dragon, "entity.ender_dragon.shoot", 0.9, 1.0);
    }
}

pub fn attack(world: World<'_>, dragon: Entity<'_>, attack: crate::abilities::Attack) {
    use crate::abilities::Attack;
    if cfg!(feature = "original-assets") {
        // Each released ability plays one cue when its attack animation starts.
        let (sound, volume, pitch) = match attack {
            Attack::Bite => ("saintsdragons:cindervane_bite", 1.0, 0.95),
            Attack::DoubleBite => ("saintsdragons:cindervane_double_bite", 1.2, 1.0),
            Attack::SlashGrab => ("saintsdragons:cindervane_slash", 1.0, 1.0),
            Attack::MagmaVolley => ("saintsdragons:cindervane_magma_volley", 2.0, 1.0),
        };
        moving(world, dragon, sound, volume, pitch);
    } else if attack != Attack::MagmaVolley {
        play(world, dragon, "entity.ender_dragon.growl", 0.8, 1.15);
    }
}

pub(crate) fn play(world: World<'_>, dragon: Entity<'_>, id: &str, volume: f32, pitch: f32) {
    if let (Some(effects), Some(view)) = (EFFECTS.get(), dragon.view()) {
        effects.play_sound(world, view.position, id, SOUND_NEUTRAL, volume, pitch);
    }
}

pub fn fire_body_start(world: World<'_>, dragon: Entity<'_>) {
    moving(
        world,
        dragon,
        event(
            "entity.blaze.shoot",
            "saintsdragons:cindervane_fire_body_start",
        ),
        1.2,
        1.0,
    );
}

pub fn flex(world: World<'_>, dragon: Entity<'_>) {
    let Some(pitch) = cindervane_flex_pitch(crate::eggs::is_juvenile(dragon), random_float())
    else {
        return;
    };
    moving(
        world,
        dragon,
        event("entity.ender_dragon.growl", "saintsdragons:cindervane_flex"),
        1.4,
        pitch,
    );
}

fn cindervane_flex_pitch(juvenile: bool, roll: f32) -> Option<f32> {
    (!juvenile).then_some(0.95 + roll * 0.05)
}

#[test]
fn cindervane_flex_pitch_matches_vocal_entry() {
    for (roll, expected) in [(0.0, 0.95), (0.5, 0.975), (1.0, 1.0)] {
        assert!((cindervane_flex_pitch(false, roll).unwrap() - expected).abs() < 1e-6);
        assert_eq!(cindervane_flex_pitch(true, roll), None);
    }
}

fn cindervane_flapping(flying: bool, vertical: f64) -> bool {
    flying && vertical > -0.1
}

#[test]
fn cindervane_flapping_requires_flight_and_strict_vertical_threshold() {
    assert!(cindervane_flapping(true, 0.0));
    assert!(cindervane_flapping(true, -0.099));
    assert!(!cindervane_flapping(true, -0.1));
    assert!(!cindervane_flapping(false, 0.5));
}

pub fn tick(world: World<'_>, mob: Entity<'_>, view: EntityView, now: u64) {
    if cfg!(feature = "original-assets") {
        return;
    }
    let id = mob.id();
    let phase = now.wrapping_add(id as u64);
    if !phase.is_multiple_of(20) {
        return;
    }
    let flying = !view.on_ground
        && (crate::flight::active(id)
            || crate::rider_flight::airborne(id, now)
            || crate::combat::cindervane_combat_air(mob));
    let (sound, volume, pitch) = if cindervane_flapping(flying, view.motion[1]) {
        (
            event("entity.ender_dragon.flap", "saintsdragons:cindervane_flap"),
            0.55,
            1.3,
        )
    } else if phase.is_multiple_of(200) {
        let grumble = match phase / 200 % 3 {
            0 => "saintsdragons:cindervane_grumble1",
            1 => "saintsdragons:cindervane_grumble2",
            _ => "saintsdragons:cindervane_grumble3",
        };
        (event("entity.ender_dragon.ambient", grumble), 0.45, 1.2)
    } else {
        return;
    };
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, view.position, sound, SOUND_NEUTRAL, volume, pitch);
    }
}
fn random_float() -> f32 {
    crate::ai::random(1 << 24) as f32 / (1 << 24) as f32
}

fn raevyx_hurt_cooldown(mounted: bool) -> u64 {
    if mounted { 15 } else { 8 }
}

fn raevyx_death_pitch(roll: f32) -> f32 {
    0.95 + (roll - 0.5) * 0.2
}

fn varasuchus_death_pitch(base: f32, roll: f32) -> f32 {
    // DieAbility centers the vocal entry's variance around its base pitch.
    base + (roll - 0.5) * 0.05 * 2.0
}

#[test]
fn varasuchus_death_pitch_matches_die_ability() {
    let (_, volume, base) = vocal("saintsdragons:varasuchus", true).unwrap();
    assert!((volume - 1.35).abs() < 1e-6);
    for (roll, expected) in [(0.0, 0.85), (0.5, 0.9), (1.0, 0.95)] {
        assert!((varasuchus_death_pitch(base, roll) - expected).abs() < 1e-6);
    }
}

/// Released SoundProfile and ability playback lifetimes, in ticks.
fn moving_duration(sound: &str) -> Option<u32> {
    let (species, cue) = sound.strip_prefix("saintsdragons:")?.split_once('_')?;
    Some(match (species, cue) {
        ("cindervane", "grumble1") => 37,
        ("cindervane", "grumble2") => 27,
        ("cindervane", "grumble3") => 39,
        ("raevyx", "grumble_1") => 52,
        ("raevyx", "grumble_2") => 72,
        ("raevyx", "grumble_3") => 43,
        ("stegonaut", "grumble1") => 54,
        ("stegonaut", "grumble2") => 83,
        ("stegonaut", "grumble3") => 60,
        ("stegonaut", "flex") => 140,
        ("stegonaut", "bite") => 59,
        ("stegonaut", "chin_slam") => 51,
        ("stegonaut", "ground_eating") => 37,
        ("stegonaut", "ground_eating_cancel") => 22,
        ("stegonaut", "ground_eating_shoot") => 75,
        ("varasuchus", "grumble1") => 161,
        ("varasuchus", "grumble2") => 136,
        ("varasuchus", "grumble3") => 135,
        ("varasuchus", "roar") => 140,
        ("varasuchus", "phase1") => 85,
        ("varasuchus", "phase2") => 60,
        ("varasuchus", "phase2_start") => 38,
        ("varasuchus", "phase2_end") => 17,
        ("varasuchus", "bucking") => 90,
        ("varasuchus", "tail_swipe") => 100,
        ("ignivorus", "grumble1") => 56,
        ("ignivorus", "grumble2") => 61,
        ("ignivorus", "grumble3") => 55,
        ("volitans", "grumble1") => 67,
        ("volitans", "grumble2") => 29,
        ("volitans", "grumble3") => 25,
        ("nulljaw", "grumble1") => 81,
        ("nulljaw", "grumble2") => 73,
        ("nulljaw", "grumble3") => 35,
        ("nulljaw", "bite") => 40,
        ("atroxiia", "grumble1" | "grumble2") => 40,
        ("atroxiia", "grumble3") => 60,
        ("atroxiia", "flex") => 80,
        ("cindervane", "hurt") => 52,
        ("raevyx" | "ignivorus", "hurt") => 40,
        ("varasuchus", "hurt") => 34,
        ("stegonaut" | "volitans", "hurt") => 30,
        ("nulljaw", "hurt") => 13,
        ("nulljaw", "die") => 44,
        ("atroxiia", "hurt") => 20,
        ("cindervane", "eat") => 33,
        ("raevyx", "eat") => 56,
        ("stegonaut", "eat") => 22,
        ("nulljaw", "eat") => 51,
        ("varasuchus", "eat") => 59,
        ("ignivorus", "eat") => 75,
        ("volitans", "eat") => 34,
        ("atroxiia", "eat") => 60,
        ("cindervane", "takeoff") => 55,
        ("cindervane", "landed") => 59,
        ("raevyx", "takeoff") => 56,
        ("raevyx", "landed") => 72,
        ("raevyx", "dodge") => 35,
        ("raevyx", "dash") => 56,
        ("ignivorus", "takeoff") => 69,
        ("ignivorus", "landed") => 42,
        ("ignivorus", "phase2_landed") => 40,
        ("ignivorus", "bite") => 60,
        ("ignivorus", "body_slam") => 53,
        ("ignivorus", "level1_charge") => 54,
        ("ignivorus", "level2_charge") => 68,
        ("ignivorus", "level3_charge") => 94,
        ("ignivorus", "level1_shoots") => 66,
        ("ignivorus", "level2_shoots") => 76,
        ("ignivorus", "level3_shoots") => 45,
        ("volitans", "takeoff") => 50,
        ("volitans", "landed") => 32,
        ("cindervane", "bite") => 25,
        ("cindervane", "double_bite") => 20,
        ("cindervane", "slash") => 40,
        ("cindervane", "magma_volley") => 66,
        ("cindervane", "fire_body_start") => 45,
        ("cindervane", "flex") => 100,
        ("raevyx", "lightning_beam_start") => 40,
        ("raevyx", "bite") => 50,
        ("raevyx", "lightning_beam_stop") => 50,
        ("raevyx", "ground_rend") => 100,
        ("raevyx", "horngore") => 19,
        ("raevyx", "roar") => 112,
        ("raevyx", "excited") => 89,
        ("raevyx", "summon_storm") => 140,
        ("raevyx", "summon_storm_air") => 115,
        ("volitans", "breath_start") => 20,
        ("volitans", "bite") => 30,
        ("volitans", "claws") => 26,
        ("volitans", "horn_gore") => 30,
        ("volitans", "breath_end") => 50,
        ("volitans", "enter_burrow") => 60,
        ("volitans", "burrow_exit") => 100,
        ("volitans", "poison_ball_ready") => 25,
        ("volitans", "poison_ball_shoot") => 52,
        _ => return None,
    })
}

/// DragonSoundSpec.moving: companion tracks the emitter for its released lifetime.
pub(crate) fn moving(world: World<'_>, mob: Entity<'_>, sound: &str, volume: f32, pitch: f32) {
    if let Some(duration) = moving_duration(sound) {
        moving_for(world, mob, sound, volume, pitch, duration);
    } else if let Some(effects) = EFFECTS.get()
        && !effects.play_entity_sound(world, mob.id(), sound, SOUND_NEUTRAL, volume, pitch)
    {
        play(world, mob, sound, volume, pitch);
    }
}

fn moving_for(
    world: World<'_>,
    mob: Entity<'_>,
    sound: &str,
    volume: f32,
    pitch: f32,
    duration: u32,
) {
    if let Some(effects) = EFFECTS.get() {
        effects.start_entity_audio(
            world,
            mob.id(),
            sound,
            SOUND_NEUTRAL,
            volume,
            pitch,
            duration,
            false,
        );
    }
}

fn atroxiia_flex_voice(roll: f32) -> (f32, f32) {
    (1.4, 0.95 + roll * 0.05)
}

pub(crate) fn atroxiia_flex(world: World<'_>, mob: Entity<'_>) {
    if cfg!(feature = "original-assets") {
        let (volume, pitch) = atroxiia_flex_voice(random_float());
        moving(world, mob, "saintsdragons:atroxiia_flex", volume, pitch);
    } else {
        play(world, mob, "minecraft:entity.ravager.roar", 1.4, 1.0);
    }
}

pub(crate) fn stegonaut_flex(world: World<'_>, mob: Entity<'_>) {
    if crate::eggs::is_juvenile(mob) {
        return;
    }
    if cfg!(feature = "original-assets") {
        let (volume, pitch) = atroxiia_flex_voice(random_float());
        moving(world, mob, "saintsdragons:stegonaut_flex", volume, pitch);
    } else {
        play(world, mob, "minecraft:entity.ravager.roar", 1.4, 1.0);
    }
}

#[derive(Clone, Copy)]
struct Ambient {
    min: u64,
    max: u64,
    seed: bool,
    weights: [f32; 2],
    voices: [(f32, f32, f32); 3],
}
fn ambient_profile(name: &str) -> Option<Ambient> {
    let (min, max, seed, weights, voices) = match name {
        "cindervane" => (
            180,
            420,
            true,
            [0.45, 0.8],
            [(1.1, 0.98, 0.06), (1.2, 0.96, 0.08), (1.0, 1.0, 0.05)],
        ),
        "raevyx" => (200, 600, true, [0.4, 0.7], [(0.8, 0.95, 0.1); 3]),
        "stegonaut" => (200, 600, true, [0.4, 0.7], [(0.6, 1.1, 0.2); 3]),
        "varasuchus" => (200, 600, true, [0.4, 0.7], [(0.8, 0.95, 0.1); 3]),
        "ignivorus" => (
            180,
            520,
            false,
            [0.34, 0.67],
            [(1.1, 0.95, 0.08), (1.15, 1.0, 0.08), (1.2, 0.9, 0.08)],
        ),
        "volitans" => (
            220,
            420,
            false,
            [0.34, 0.67],
            [(1.0, 0.98, 0.08), (1.0, 0.98, 0.08), (1.0, 1.0, 0.06)],
        ),
        "nulljaw" => (220, 420, true, [0.34, 0.67], [(1.0, 1.0, 0.08); 3]),
        "atroxiia" => (
            200,
            600,
            true,
            [1.0 / 3.0, 2.0 / 3.0],
            [(1.0, 0.95, 0.1); 3],
        ),
        _ => return None,
    };
    Some(Ambient {
        min,
        max,
        seed,
        weights,
        voices,
    })
}
impl Ambient {
    fn delay(self, first: bool) -> u64 {
        self.min + crate::ai::random(self.max - self.min + 1)
            - if first && self.seed {
                crate::ai::random(80)
            } else {
                0
            }
    }
    fn voice(self, roll: f32) -> usize {
        if roll < self.weights[0] {
            0
        } else if roll < self.weights[1] {
            1
        } else {
            2
        }
    }
}

/// DragonEntity.tickAmbientVocalSounds resets its timer even when the selector
/// or DragonSoundHandler suppresses the vocal. The individual species decide
/// whether to pause the timer before reaching that method.
fn ambient_gate(name: &str, juvenile: bool, sitting: bool, targeting: bool) -> (bool, bool) {
    let pause = match name {
        "cindervane" | "atroxiia" => juvenile || targeting,
        "ignivorus" | "volitans" => juvenile || targeting || sitting,
        "varasuchus" => juvenile || sitting,
        _ => false,
    };
    let mute = juvenile
        || (sitting && !matches!(name, "nulljaw" | "raevyx"))
        || (targeting && matches!(name, "stegonaut" | "raevyx" | "varasuchus"));
    (pause, mute)
}

fn ambient_voice(name: &str, sitting: bool, profile: Ambient, roll: f32) -> usize {
    if name == "raevyx" && sitting {
        0
    } else {
        profile.voice(roll)
    }
}

fn pauses_ambient_for_sleep(name: &str) -> bool {
    matches!(
        name,
        "cindervane"
            | "ignivorus"
            | "varasuchus"
            | "volitans"
            | "atroxiia"
            | "stegonaut"
            | "raevyx"
    )
}

#[test]
fn stegonaut_and_raevyx_pause_grumble_timers_during_sleep() {
    assert!(pauses_ambient_for_sleep("stegonaut"));
    assert!(pauses_ambient_for_sleep("raevyx"));
}

fn ambient_pitch(name: &str, base: f32, variance: f32, roll: f32) -> f32 {
    // NulljawSoundProfile alone centers its pitch variance around zero.
    base + if name == "nulljaw" { roll - 0.5 } else { roll } * variance
}

fn investigation_vocal(name: &str, juvenile: bool, clip: &str) -> bool {
    matches!(
        name,
        "volitans" | "ignivorus" | "atroxiia" | "raevyx" | "varasuchus"
    ) && !juvenile
        && clip == "investigating"
}

#[test]
fn varasuchus_sound_profile_matches_released_cues() {
    assert!(investigation_vocal("varasuchus", false, "investigating"));
    assert!(!investigation_vocal("varasuchus", true, "investigating"));
    for (cue, duration) in [
        ("roar", 140),
        ("phase1", 85),
        ("phase2", 60),
        ("phase2_start", 38),
        ("phase2_end", 17),
    ] {
        assert_eq!(
            moving_duration(&format!("saintsdragons:varasuchus_{cue}")),
            Some(duration)
        );
    }
}

#[test]
fn varasuchus_hurt_uses_actual_ability_volume() {
    // HurtAbility plays at 1.2; the 1.1 vocal entry is not used by it.
    let (cue, volume, _) = vocal("saintsdragons:varasuchus", false).unwrap();
    assert_eq!(cue, "saintsdragons:varasuchus_hurt");
    assert!((volume - 1.2).abs() < 1e-6);
    assert_eq!(moving_duration(cue), Some(34));
}

#[derive(Default)]
struct AudioState {
    remaining: u64,
    last: u64,
    on_ground: Option<bool>,
    swarm_ambient: i32,
    investigating: bool,
    varasuchus_sleep_until: u64,
    hurt_until: u64,
    raevyx_hurt_ability_until: u64,
    nulljaw_hurt_ability_until: u64,
    nulljaw_grumble: Option<(&'static str, u64)>,
    dive_position: Option<[f64; 3]>,
    dive_sent: Option<(f32, u64)>,
}

const RAEVYX_DIVE_LOOP: &str = "saintsdragons:raevyx_dive_loop";

// DragonDiveEffectIntensity: both measured displacement and velocity count,
// and the dive-exit throttle hold maintains the sound while pulling up.
fn dive_intensity(velocity: [f64; 3], delta: [f64; 3], hold: u8) -> f32 {
    let length = |v: [f64; 3]| v.into_iter().map(|x| x * x).sum::<f64>().sqrt();
    let speed = ((length(velocity).max(length(delta)) - 1.2) / 2.8).clamp(0.0, 1.0);
    let down = ((-velocity[1]).max(-delta[1]) - 0.3) / 1.05;
    (speed
        * down
            .clamp(0.0, 1.0)
            .max((f64::from(hold) / 60.0).clamp(0.0, 1.0))) as f32
}

#[derive(Clone, Copy)]
enum DiveAudio {
    Start(f32, u32),
    Stop,
}

impl AudioState {
    fn dive_audio(
        &mut self,
        eligible: bool,
        flying: bool,
        view: EntityView,
        hold: u8,
        now: u64,
    ) -> Option<DiveAudio> {
        let delta = self
            .dive_position
            .filter(|_| self.last.saturating_add(1) == now)
            .map_or([0.0; 3], |p| {
                std::array::from_fn(|i| view.position[i] - p[i])
            });
        self.dive_position = Some(view.position);
        if !eligible {
            return self.dive_sent.take().map(|_| DiveAudio::Stop);
        }
        let intensity = if flying {
            dive_intensity(view.motion, delta, hold)
        } else {
            0.0
        };
        if intensity == 0.0 {
            if let Some((previous, sent)) = self.dive_sent {
                if previous > 0.0 {
                    self.dive_sent = Some((0.0, now));
                    return Some(DiveAudio::Start(0.0, 14));
                }
                if now.saturating_sub(sent) >= 14 {
                    self.dive_sent = None;
                }
            }
            return None;
        }
        if self.dive_sent.is_none_or(|(previous, sent)| {
            previous == 0.0
                || (previous - intensity).abs() >= 0.025
                || now.saturating_sub(sent) >= 60
        }) {
            self.dive_sent = Some((intensity, now));
            return Some(DiveAudio::Start(intensity, 120));
        }
        None
    }
}

#[test]
fn raevyx_dive_intensity_uses_motion_displacement_and_exit_hold() {
    assert_eq!(dive_intensity([0.0, -0.3, 1.0], [0.0; 3], 0), 0.0);
    assert_eq!(dive_intensity([0.0; 3], [4.0, -1.35, 0.0], 0), 1.0);
    assert_eq!(dive_intensity([4.0, 0.1, 0.0], [0.0; 3], 30), 0.5);
}

impl AudioState {
    // HurtAbility is an overlay: its 11 active ticks and 10 cooldown ticks
    // are independent of the bite and teleport ability tracks.
    fn try_nulljaw_hurt(&mut self, now: u64) -> bool {
        if now < self.nulljaw_hurt_ability_until {
            return false;
        }
        self.nulljaw_hurt_ability_until = now + 21;
        true
    }

    fn try_raevyx_hurt(&mut self, now: u64, mounted: bool) -> bool {
        if now < self.hurt_until {
            return false;
        }
        self.hurt_until = now + raevyx_hurt_cooldown(mounted);
        if now < self.raevyx_hurt_ability_until {
            return false;
        }
        // HurtAbility runs for 11 ticks and cools down for 10 more.
        self.raevyx_hurt_ability_until = now + 21;
        true
    }
}

#[test]
fn nulljaw_hurt_overlay_does_not_restart_during_active_or_cooldown_ticks() {
    let mut audio = AudioState::default();
    assert!(audio.try_nulljaw_hurt(100));
    assert!(!audio.try_nulljaw_hurt(110));
    assert!(!audio.try_nulljaw_hurt(120));
    assert!(audio.try_nulljaw_hurt(121));
}

fn nulljaw_grumble_animation(index: usize, now: u64) -> (&'static str, u64) {
    let (clip, ticks) = [("grumble1", 41), ("grumble2", 34), ("grumble3", 35)][index];
    (clip, now + ticks)
}

pub(crate) fn nulljaw_vocal_clip(id: i32, now: u64, movement: &'static str) -> &'static str {
    // shortcut: the single rig controller cannot blend vocal and movement clips.
    if !matches!(movement, "idle" | "hover") {
        return movement;
    }
    AUDIO
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&id))
        .and_then(|state| state.nulljaw_grumble)
        .filter(|(_, until)| now < *until)
        .map_or(movement, |(clip, _)| clip)
}

fn cindervane_pauses_vocal(clip: &str, locked: bool) -> bool {
    locked
        || matches!(
            clip,
            "sit_down" | "sit_up" | "flex" | "takeoff" | "landing" | "landed"
        )
}

#[test]
fn cindervane_ambient_timer_pauses_during_sleep_and_transitions() {
    assert!(pauses_ambient_for_sleep("cindervane"));
    for clip in ["sit_down", "sit_up", "flex", "takeoff", "landing", "landed"] {
        assert!(cindervane_pauses_vocal(clip, false));
    }
    assert!(cindervane_pauses_vocal("idle", true));
    assert!(!cindervane_pauses_vocal("sit", false));
    assert!(!cindervane_pauses_vocal("glide", false));
}
static AUDIO: Mutex<Option<HashMap<i32, AudioState>>> = Mutex::new(None);
fn forget(id: i32) {
    if let Some(all) = AUDIO
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.remove(&id);
    }
}
pub fn sweep(now: u64) {
    if let Some(all) = AUDIO
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.retain(|_, state| now.saturating_sub(state.last) < 200);
    }
}

/// Server-side ambient vocal and flight-transition timing. Movement sound
/// keyframes are played by the companion's GeckoLib animation controller.
pub fn tick_clip(
    world: World<'_>,
    mob: Entity<'_>,
    name: &str,
    view: EntityView,
    clip: &'static str,
    now: u64,
) {
    if !cfg!(feature = "original-assets") {
        return;
    }
    let juvenile = name.starts_with("baby_");
    let name = name.strip_prefix("baby_").unwrap_or(name);
    let profile = ambient_profile(name);
    let swarm = matches!(name, "latcher" | "winged" | "whettled");
    if profile.is_none() && !swarm && name != "mossback" {
        return;
    }
    let sleeping = pauses_ambient_for_sleep(name) && crate::roost::sleep_clip(mob.id()).is_some();
    let riding = matches!(name, "cindervane" | "volitans" | "nulljaw")
        && MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    let targeting =
        profile.is_some() && crate::MOB_AI.get().and_then(|ai| ai.target(mob)).is_some();
    let sitting = profile.is_some() && crate::taming::order_name(mob) == "stay";
    let (pause_vocal, mute_vocal) = ambient_gate(name, juvenile, sitting, targeting);
    let cindervane_attack = name == "cindervane"
        && (crate::combat::active_attack(mob).is_some() || crate::combat::fire_active(mob));
    let cindervane_busy = name == "cindervane"
        && cindervane_pauses_vocal(
            clip,
            crate::combat::flexing(mob)
                || crate::combat::sitting_transition(mob)
                || crate::rider_flight::landing_locked(mob.id(), now),
        );
    let volitans_busy = name == "volitans"
        && (crate::combat_volitans::sleep_blocked(mob)
            || crate::combat_volitans::rescue_blocked(mob)
            || volitans_pauses_vocal(clip));
    let ignivorus_busy = name == "ignivorus" && crate::combat_ignivorus::pauses_vocal(mob);
    let atroxiia_busy = name == "atroxiia"
        && (crate::combat_atroxiia::pauses_vocal(mob)
            || matches!(clip, "sit_down" | "sit_up" | "hurt"));
    let (raevyx_locked, raevyx_ability) = if name == "raevyx" {
        crate::combat_raevyx::ambient_blocks(mob)
    } else {
        (false, false)
    };
    let (vara_locked, vara_ability) = if name == "varasuchus" {
        crate::combat_varasuchus::ambient_blocks(mob)
    } else {
        (false, false)
    };
    let tick_vocal = !pause_vocal
        && !sleeping
        && !riding
        && !cindervane_attack
        && !cindervane_busy
        && !volitans_busy
        && !ignivorus_busy
        && !atroxiia_busy
        && !raevyx_locked
        && !(name == "raevyx" && crate::combat::sitting_transition(mob))
        && !vara_locked
        && !(name == "varasuchus"
            && matches!(clip, "sit_down" | "sit_up" | "sit_down2" | "sit_up2"))
        && clip != "die"
        && !(matches!(name, "cindervane" | "volitans")
            && matches!(clip, "takeoff" | "landing" | "landed"))
        && !(name == "ignivorus" && matches!(clip, "bulldozing" | "leap"));
    let dive_eligible = name == "raevyx"
        && !juvenile
        && crate::dragon_config::extra_bool("raevyx", "dive_loop_enabled", true)
        && MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    let dive_flying = dive_eligible
        && crate::rider_flight::airborne(mob.id(), now)
        && !mob.water_contact().is_some_and(|(wet, _, _)| wet)
        && !view.on_ground;
    let dive_hold = if dive_eligible {
        crate::rider_flight::dive_hold(mob.id(), now)
    } else {
        0
    };
    let (voice, transition, swarm_voice, investigate, dive_audio) = {
        let mut all = AUDIO.lock().unwrap_or_else(PoisonError::into_inner);
        let state = all.get_or_insert_default().entry(mob.id()).or_default();
        if state.on_ground.is_some() && state.last == now {
            return;
        }
        let dive_audio = if name == "raevyx" {
            state.dive_audio(dive_eligible, dive_flying, view, dive_hold, now)
        } else {
            None
        };
        let voice = profile.and_then(|p| {
            if matches!(name, "cindervane" | "varasuchus" | "raevyx") && sleeping {
                state.varasuchus_sleep_until = now + 10;
            }
            if state.remaining == 0 {
                state.remaining = p.delay(true);
            }
            if !tick_vocal || now < state.varasuchus_sleep_until {
                return None;
            }
            state.remaining -= 1;
            if state.remaining != 0 {
                return None;
            }
            state.remaining = p.delay(false);
            if mute_vocal || vara_ability || raevyx_ability || (clip == "hurt" && name != "nulljaw")
            {
                return None;
            }
            let i = ambient_voice(name, sitting, p, random_float());
            Some((i, p.voices[i]))
        });
        if name == "nulljaw"
            && let Some((index, _)) = voice
        {
            state.nulljaw_grumble = Some(nulljaw_grumble_animation(index, now));
        }
        let transition = state
            .on_ground
            .filter(|old| *old != view.on_ground)
            .map(|_| view.on_ground);
        // AbstractDraconianSwarmEntity.getAmbientSound uses the vanilla Mob timer.
        let swarm_voice = if swarm {
            let due = (crate::ai::random(1000) as i32) < state.swarm_ambient;
            state.swarm_ambient = if due { -80 } else { state.swarm_ambient + 1 };
            due
        } else {
            false
        };
        state.on_ground = Some(view.on_ground);
        state.last = now;
        let investigate = investigation_vocal(name, juvenile, clip);
        let start_investigation = investigate && !state.investigating;
        state.investigating = investigate;
        (
            voice,
            transition,
            swarm_voice,
            start_investigation,
            dive_audio,
        )
    };
    if let (Some(action), Some(effects)) = (dive_audio, EFFECTS.get()) {
        match action {
            DiveAudio::Start(intensity, duration) => {
                let volume = intensity * 1.35;
                let pitch = 0.92 + intensity * 0.18;
                let updated = crate::CLIENT_PRESENTATION
                    .get()
                    .is_some_and(|presentation| {
                        presentation.update_moving_audio(
                            world,
                            mob.id(),
                            RAEVYX_DIVE_LOOP,
                            volume,
                            pitch,
                            duration,
                        )
                    });
                if !updated {
                    effects.start_entity_audio(
                        world,
                        mob.id(),
                        RAEVYX_DIVE_LOOP,
                        SOUND_NEUTRAL,
                        volume,
                        pitch,
                        duration,
                        true,
                    );
                }
            }
            DiveAudio::Stop => {
                effects.stop_entity_audio(world, mob.id(), RAEVYX_DIVE_LOOP);
            }
        }
    }
    if investigate {
        play(
            world,
            mob,
            &format!("saintsdragons:{name}_investigating"),
            1.0,
            1.0,
        );
    }
    if swarm_voice && let Some(effects) = EFFECTS.get() {
        // SoundSource.HOSTILE is ordinal 5.
        effects.play_sound(
            world,
            view.position,
            &format!("saintsdragons:draconian_swarm_idle{}", crate::ai::random(3)),
            5,
            1.0,
            1.0,
        );
    }
    if let Some((i, (volume, pitch, variance))) = voice {
        let separator = if name == "raevyx" { "_" } else { "" };
        moving(
            world,
            mob,
            &format!("saintsdragons:{name}_grumble{separator}{}", i + 1),
            volume,
            ambient_pitch(name, pitch, variance, random_float()),
        );
    }
    if let Some(landed) = transition {
        // shortcut: ground contact is the available flight transition signal for roster carriers.
        let params = match (name, landed) {
            ("raevyx", true) if MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty()) => None,
            ("cindervane" | "raevyx", true) => Some((1.0, 1.0)),
            ("cindervane", false) if clip == "takeoff" => Some((1.2, 1.0)),
            ("raevyx", false) if view.motion[1] > 0.08 => Some((1.2, 0.94 + random_float() * 0.12)),
            ("ignivorus", true) => Some((1.0, 1.0)),
            ("ignivorus", false) if view.motion[1] > 0.08 => Some((1.0, 1.0)),
            ("volitans", _) => Some((2.0, 1.0)),
            _ => None,
        };
        if let Some((volume, pitch)) = params
            && !juvenile
        {
            let suffix = if landed {
                landing_cue(name == "ignivorus" && crate::combat_ignivorus::phase_two(mob))
            } else {
                "takeoff"
            };
            moving(
                world,
                mob,
                &format!("saintsdragons:{name}_{suffix}"),
                volume,
                pitch,
            );
        }
    }
}

fn landing_cue(phase_two: bool) -> &'static str {
    if phase_two { "phase2_landed" } else { "landed" }
}

#[test]
fn ignivorus_phase_two_landing_sound() {
    assert_eq!(
        moving_duration(&format!("saintsdragons:ignivorus_{}", landing_cue(true))),
        Some(40)
    );
    assert_eq!(
        moving_duration(&format!("saintsdragons:ignivorus_{}", landing_cue(false))),
        Some(42)
    );
}

fn volitans_pauses_vocal(clip: &str) -> bool {
    matches!(
        clip,
        "sit"
            | "sit_down"
            | "sit_up"
            | "fly_idle"
            | "hover"
            | "takeoff"
            | "landing"
            | "landed"
            | "breath_start"
            | "breathing"
            | "breath_end"
            | "enter_burrow"
            | "burrow_idle"
            | "burrow_move"
            | "burrow_exit"
            | "dash_forward"
            | "dash_backwards"
            | "dodge_left"
            | "dodge_right"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nulljaw_grumbles_select_the_matching_released_animation() {
        for (index, clip, ticks) in [
            (0, "grumble1", 41),
            (1, "grumble2", 34),
            (2, "grumble3", 35),
        ] {
            assert_eq!(nulljaw_grumble_animation(index, 100), (clip, 100 + ticks));
        }
    }
    #[test]
    fn nulljaw_vocal_profile_durations_and_centered_pitch() {
        for (cue, ticks) in [
            ("grumble1", 81),
            ("grumble2", 73),
            ("grumble3", 35),
            ("eat", 51),
            ("hurt", 13),
            ("die", 44),
        ] {
            assert_eq!(
                moving_duration(&format!("saintsdragons:nulljaw_{cue}")),
                Some(ticks)
            );
        }
        assert!((ambient_pitch("nulljaw", 1.0, 0.08, 0.0) - 0.96).abs() < 1e-6);
        assert!((ambient_pitch("nulljaw", 1.0, 0.08, 1.0) - 1.04).abs() < 1e-6);
    }
    #[test]
    fn raevyx_investigation_is_adult_only() {
        assert!(investigation_vocal("raevyx", false, "investigating"));
        assert!(!investigation_vocal("raevyx", true, "investigating"));
        assert!(!investigation_vocal("raevyx", false, "idle"));
    }

    #[test]
    fn raevyx_hurt_and_death_use_ability_timing_and_pitch() {
        assert_eq!(raevyx_hurt_cooldown(false), 8);
        assert_eq!(raevyx_hurt_cooldown(true), 15);
        let mut audio = AudioState::default();
        assert!(audio.try_raevyx_hurt(0, false));
        assert!(!audio.try_raevyx_hurt(7, false));
        assert!(!audio.try_raevyx_hurt(8, true));
        assert!(!audio.try_raevyx_hurt(21, true));
        assert!(audio.try_raevyx_hurt(23, true));
        assert_eq!(moving_duration("saintsdragons:raevyx_hurt"), Some(40));
        assert!((raevyx_death_pitch(0.0) - 0.85).abs() < 1e-6);
        assert!((raevyx_death_pitch(1.0) - 1.05).abs() < 1e-6);
    }
    #[test]
    fn raevyx_dodge_sound_follows_entity_for_release_duration() {
        assert_eq!(moving_duration("saintsdragons:raevyx_dodge"), Some(35));
        assert_eq!(moving_duration("saintsdragons:raevyx_dash"), Some(56));
    }
    #[test]
    fn nulljaw_bite_sound_follows_entity_for_release_duration() {
        assert_eq!(moving_duration("saintsdragons:nulljaw_bite"), Some(40));
    }
    #[test]
    fn varasuchus_tail_swipe_outlasts_first_phase_dash() {
        assert_eq!(
            moving_duration("saintsdragons:varasuchus_tail_swipe"),
            Some(100)
        );
    }
    #[test]
    fn stegonaut_vocal_profile_matches_release() {
        let (_, volume, _) = vocal("saintsdragons:stegonaut", false).unwrap();
        // HurtAbility supplies the actual playback volume, not the unused vocal entry.
        assert!((volume - 1.2).abs() < 1e-6);
        assert_eq!(moving_duration("saintsdragons:stegonaut_hurt"), Some(30));
        assert_eq!(vocal("saintsdragons:stegonaut", true).unwrap().1, 1.2);
        assert_eq!(moving_duration("saintsdragons:stegonaut_die"), None);
        let profile = ambient_profile("stegonaut").unwrap();
        assert_eq!(profile.voices, [(0.6, 1.1, 0.2); 3]);
        for (i, ticks) in [54, 83, 60].into_iter().enumerate() {
            assert_eq!(
                moving_duration(&format!("saintsdragons:stegonaut_grumble{}", i + 1)),
                Some(ticks)
            );
        }
        assert_eq!(moving_duration("saintsdragons:stegonaut_flex"), Some(140));
        assert_eq!(moving_duration("saintsdragons:stegonaut_bite"), Some(59));
        assert_eq!(
            moving_duration("saintsdragons:stegonaut_chin_slam"),
            Some(51)
        );
        let (volume, pitch) = atroxiia_flex_voice(0.5);
        assert!((volume - 1.4).abs() < 1e-6);
        assert!((pitch - 0.975).abs() < 1e-6);
    }
    #[test]
    fn atroxiia_vocal_windows_and_flex_pitch_match_profile() {
        let p = ambient_profile("atroxiia").unwrap();
        assert_eq!((p.min, p.max, p.seed), (200, 600, true));
        assert_eq!(p.voices, [(1.0, 0.95, 0.1); 3]);
        for (i, duration) in [40, 40, 60].into_iter().enumerate() {
            assert_eq!(
                moving_duration(&format!("saintsdragons:atroxiia_grumble{}", i + 1)),
                Some(duration)
            );
        }
        assert_eq!(moving_duration("saintsdragons:atroxiia_flex"), Some(80));
        assert_eq!(
            moving_duration("saintsdragons:atroxiia_investigating"),
            None
        );
        assert_eq!(atroxiia_flex_voice(0.0), (1.4, 0.95));
        assert_eq!(atroxiia_flex_voice(1.0), (1.4, 1.0));
        assert!(investigation_vocal("atroxiia", false, "investigating"));
        assert!(!investigation_vocal("atroxiia", true, "investigating"));
        assert!(!investigation_vocal("atroxiia", false, "idle"));
    }
    #[test]
    fn ignivorus_vocals_match_release_profile() {
        let p = ambient_profile("ignivorus").unwrap();
        assert_eq!((p.min, p.max, p.seed), (180, 520, false));
        assert_eq!([p.voice(0.33), p.voice(0.34), p.voice(0.67)], [0, 1, 2]);
        assert_eq!(
            p.voices,
            [(1.1, 0.95, 0.08), (1.15, 1.0, 0.08), (1.2, 0.9, 0.08)]
        );
        for (i, duration) in [56, 61, 55].into_iter().enumerate() {
            assert_eq!(
                moving_duration(&format!("saintsdragons:ignivorus_grumble{}", i + 1)),
                Some(duration)
            );
        }
        assert!((ambient_pitch("ignivorus", 0.95, 0.08, 0.5) - 0.99).abs() < 0.0001);
    }
    #[test]
    fn released_moving_durations() {
        assert_eq!(
            moving_duration("saintsdragons:varasuchus_grumble1"),
            Some(161)
        );
        assert_eq!(moving_duration("saintsdragons:raevyx_grumble_2"), Some(72));
        assert_eq!(moving_duration("saintsdragons:raevyx_roar"), Some(112));
        assert_eq!(
            moving_duration("saintsdragons:raevyx_summon_storm"),
            Some(140)
        );
        assert_eq!(
            moving_duration("saintsdragons:raevyx_summon_storm_air"),
            Some(115)
        );
        assert_eq!(
            moving_duration("saintsdragons:cindervane_magma_volley"),
            Some(66)
        );
        assert_eq!(moving_duration("saintsdragons:atroxiia_eat"), Some(60));
        assert_eq!(
            moving_duration("saintsdragons:volitans_enter_burrow"),
            Some(60)
        );
        assert_eq!(
            moving_duration("saintsdragons:volitans_burrow_exit"),
            Some(100)
        );
        assert_eq!(
            moving_duration("saintsdragons:volitans_poison_ball_ready"),
            Some(25)
        );
        assert_eq!(moving_duration("saintsdragons:volitans_claws"), Some(26));
        assert_eq!(
            moving_duration("saintsdragons:volitans_horn_gore"),
            Some(30)
        );
        assert_eq!(
            moving_duration("saintsdragons:volitans_poison_ball_shoot"),
            Some(52)
        );
        assert_eq!(moving_duration("saintsdragons:unknown"), None);
    }
    #[test]
    fn ambient_delays_and_weight_boundaries() {
        let p = ambient_profile("cindervane").unwrap();
        for _ in 0..100 {
            assert!((101..=420).contains(&p.delay(true)));
            assert!((180..=420).contains(&p.delay(false)));
        }
        assert_eq!([p.voice(0.0), p.voice(0.45), p.voice(0.8)], [0, 1, 2]);
        assert!(ambient_profile("moop").is_none());
    }
    #[test]
    fn volitans_vocals_match_release_profile() {
        let p = ambient_profile("volitans").unwrap();
        assert_eq!((p.min, p.max, p.seed), (220, 420, false));
        assert_eq!([p.voice(0.0), p.voice(0.34), p.voice(0.67)], [0, 1, 2]);
        for (i, duration) in [67, 29, 25].into_iter().enumerate() {
            assert_eq!(
                moving_duration(&format!("saintsdragons:volitans_grumble{}", i + 1)),
                Some(duration)
            );
        }
        assert!((ambient_pitch("volitans", 0.98, 0.08, 0.5) - 1.02).abs() < 0.0001);
        for clip in [
            "fly_idle",
            "takeoff",
            "landing",
            "breathing",
            "burrow_move",
            "dash_forward",
        ] {
            assert!(volitans_pauses_vocal(clip));
        }
        assert!(!volitans_pauses_vocal("glide"));
    }
    #[test]
    fn ambient_gates_distinguish_paused_timers_from_muted_vocals() {
        assert_eq!(ambient_gate("stegonaut", false, true, false), (false, true));
        assert_eq!(ambient_gate("stegonaut", false, false, true), (false, true));
        assert_eq!(ambient_gate("atroxiia", false, false, true), (true, false));
        assert_eq!(ambient_gate("nulljaw", false, true, false), (false, false));
        assert_eq!(ambient_gate("nulljaw", true, false, false), (false, true));
        assert_eq!(
            ambient_gate("varasuchus", false, false, true),
            (false, true)
        );
        assert!((ambient_pitch("nulljaw", 1.0, 0.08, 0.0) - 0.96).abs() < 0.0001);
        assert!((ambient_pitch("raevyx", 1.0, 0.08, 0.0) - 1.0).abs() < 0.0001);
    }
    #[test]
    fn sitting_raevyx_grumbles_first_voice_without_muting_timer() {
        let profile = ambient_profile("raevyx").unwrap();
        assert_eq!(ambient_gate("raevyx", false, true, false), (false, false));
        assert_eq!(ambient_gate("raevyx", true, true, false), (false, true));
        assert_eq!(ambient_gate("raevyx", false, true, true), (false, true));
        assert_eq!(ambient_voice("raevyx", true, profile, 0.95), 0);
        assert_eq!(ambient_voice("raevyx", false, profile, 0.95), 2);
    }
    #[test]
    fn moop_hurt_uses_generic_sound() {
        assert_eq!(
            vocal("saintsdragons:moop", false).unwrap().0,
            "minecraft:entity.generic.hurt"
        );
    }
}
