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
            moving(world, dragon, sound, volume, pitch);
        } else {
            play(world, dragon, sound, volume, pitch);
        }
    }
}

pub fn eat(world: World<'_>, dragon: Entity<'_>, food: &str) {
    // DragonHuntAndEatBehaviour.spawnEatingParticles: use the actual food's texture.
    if let (Some(effects), Some(view), Some(body)) = (EFFECTS.get(), dragon.view(), dragon.body()) {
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
    let name = MOBS
        .get()
        .and_then(|mobs| mobs.kind(dragon))
        .and_then(|kind| kind.strip_prefix("saintsdragons:"));
    if cfg!(feature = "original-assets")
        && let Some(name) = name
        && ambient_profile(name).is_some()
    {
        let pitch = if !matches!(name, "atroxiia" | "nulljaw") && crate::eggs::is_juvenile(dragon) {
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

pub fn death(world: World<'_>, dragon: Entity<'_>) {
    forget(dragon.id());
    let Some(kind) = MOBS.get().and_then(|mobs| mobs.kind(dragon)) else {
        return;
    };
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
        vocal(kind, true)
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

fn play(world: World<'_>, dragon: Entity<'_>, id: &str, volume: f32, pitch: f32) {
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
    moving(
        world,
        dragon,
        event("entity.ender_dragon.growl", "saintsdragons:cindervane_flex"),
        1.4,
        0.95,
    );
}

pub fn tick(world: World<'_>, id: i32, view: EntityView, now: u64) {
    if cfg!(feature = "original-assets") {
        return;
    }
    let phase = now.wrapping_add(id as u64);
    if !phase.is_multiple_of(20) {
        return;
    }
    let (sound, volume, pitch) = if !view.on_ground && view.motion[1] > 0.08 {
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
        ("varasuchus", "grumble1") => 161,
        ("varasuchus", "grumble2") => 136,
        ("varasuchus", "grumble3") => 135,
        ("ignivorus", "grumble1") => 56,
        ("ignivorus", "grumble2") => 61,
        ("ignivorus", "grumble3") => 55,
        ("volitans", "grumble1") => 67,
        ("volitans", "grumble2") => 29,
        ("volitans", "grumble3") => 25,
        ("nulljaw", "grumble1") => 81,
        ("nulljaw", "grumble2") => 73,
        ("nulljaw", "grumble3") => 35,
        ("atroxiia", "grumble1" | "grumble2") => 40,
        ("atroxiia", "grumble3") => 60,
        ("cindervane", "hurt") => 52,
        ("raevyx" | "ignivorus", "hurt") => 40,
        ("varasuchus", "hurt") => 34,
        ("stegonaut" | "volitans", "hurt") => 30,
        ("nulljaw", "hurt") => 44,
        ("atroxiia", "hurt") => 20,
        ("cindervane", "eat") => 33,
        ("raevyx", "eat") => 56,
        ("stegonaut" | "nulljaw", "eat") => 22,
        ("varasuchus", "eat") => 59,
        ("ignivorus", "eat") => 75,
        ("volitans", "eat") => 34,
        ("atroxiia", "eat") => 60,
        ("cindervane", "takeoff") => 55,
        ("cindervane", "landed") => 59,
        ("raevyx", "takeoff") => 56,
        ("raevyx", "landed") => 72,
        ("ignivorus", "takeoff") => 69,
        ("ignivorus", "landed") => 42,
        ("volitans", "takeoff") => 50,
        ("volitans", "landed") => 32,
        ("cindervane", "bite") => 25,
        ("cindervane", "double_bite") => 20,
        ("cindervane", "slash") => 40,
        ("cindervane", "magma_volley") => 66,
        ("cindervane", "fire_body_start") => 45,
        ("cindervane", "flex") => 100,
        ("raevyx", "lightning_beam_start") => 40,
        ("raevyx", "lightning_beam_stop") => 50,
        ("volitans", "breath_start") => 20,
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
    if let Some(effects) = EFFECTS.get() {
        if let Some(duration) = moving_duration(sound) {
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
        } else if !effects.play_entity_sound(world, mob.id(), sound, SOUND_NEUTRAL, volume, pitch) {
            play(world, mob, sound, volume, pitch);
        }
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
        || (sitting && name != "nulljaw")
        || (targeting && matches!(name, "stegonaut" | "raevyx" | "varasuchus"));
    (pause, mute)
}

fn ambient_pitch(name: &str, base: f32, variance: f32, roll: f32) -> f32 {
    // NulljawSoundProfile alone centers its pitch variance around zero.
    base + if name == "nulljaw" { roll - 0.5 } else { roll } * variance
}

#[derive(Default)]
struct AudioState {
    remaining: u64,
    last: u64,
    on_ground: Option<bool>,
    swarm_ambient: i32,
    fire_body_loop: bool,
    cindervane_takeoff_cued: bool,
}

impl AudioState {
    fn fire_body_transition(&mut self, active: bool) -> Option<bool> {
        (std::mem::replace(&mut self.fire_body_loop, active) != active).then_some(active)
    }

    fn cindervane_flight_transition(
        &mut self,
        grounded: bool,
        launching: bool,
        takeoff_clip: bool,
        wet: bool,
    ) -> Option<bool> {
        let contact = self.on_ground.filter(|old| *old != grounded);
        self.on_ground = Some(grounded);
        if wet {
            self.cindervane_takeoff_cued = false;
            return None;
        }
        if grounded && !launching {
            self.cindervane_takeoff_cued = false;
            if contact == Some(false) {
                return Some(true);
            }
        }
        if !self.cindervane_takeoff_cued && (launching || (contact == Some(true) && takeoff_clip)) {
            self.cindervane_takeoff_cued = true;
            return Some(false);
        }
        None
    }
}

/// CindervaneFireBodySoundController: one entity-bound loop while the fire
/// stance is active. The host removes it when the carrier disappears.
pub(crate) fn fire_body_loop(world: World<'_>, mob: Entity<'_>, active: bool) {
    if !cfg!(feature = "original-assets") {
        return;
    }
    let transition = {
        let mut all = AUDIO.lock().unwrap_or_else(PoisonError::into_inner);
        let state = all.get_or_insert_default().entry(mob.id()).or_default();
        state.fire_body_transition(active)
    };
    if let Some(active) = transition
        && let Some(effects) = EFFECTS.get()
    {
        let key = "saintsdragons:cindervane_fire_body_loop";
        if active {
            effects.start_entity_audio(world, mob.id(), key, SOUND_NEUTRAL, 1.2, 1.0, 1001, true);
        } else {
            effects.stop_entity_audio(world, mob.id(), key);
        }
    }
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
    let sleeping =
        matches!(name, "ignivorus" | "varasuchus") && crate::roost::sleep_clip(mob.id()).is_some();
    let riding = matches!(name, "cindervane" | "volitans" | "nulljaw")
        && MOBS.get().is_some_and(|m| !m.passengers(mob).is_empty());
    let targeting =
        profile.is_some() && crate::MOB_AI.get().and_then(|ai| ai.target(mob)).is_some();
    let sitting = profile.is_some() && crate::taming::order_name(mob) == "stay";
    let (pause_vocal, mute_vocal) = ambient_gate(name, juvenile, sitting, targeting);
    let cindervane_attack = name == "cindervane"
        && (crate::combat::active_attack(mob).is_some() || crate::combat::fire_active(mob));
    let cindervane_launch = name == "cindervane"
        && crate::combat::flight_phase(mob) == Some(crate::combat::FlightPhase::Launch);
    let cindervane_wet = name == "cindervane"
        && (mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
            || crate::combat::air::water(world, view.position));
    let tick_vocal = !pause_vocal
        && !sleeping
        && !riding
        && !cindervane_attack
        && clip != "die"
        && !(matches!(name, "cindervane" | "volitans")
            && matches!(clip, "takeoff" | "landing" | "landed"))
        && !(name == "ignivorus" && matches!(clip, "bulldozing" | "leap"));
    let (voice, transition, swarm_voice) = {
        let mut all = AUDIO.lock().unwrap_or_else(PoisonError::into_inner);
        let state = all.get_or_insert_default().entry(mob.id()).or_default();
        if state.on_ground.is_some() && state.last == now {
            return;
        }
        let voice = profile.and_then(|p| {
            if state.remaining == 0 {
                state.remaining = p.delay(true);
            }
            if !tick_vocal {
                return None;
            }
            state.remaining -= 1;
            if state.remaining != 0 {
                return None;
            }
            state.remaining = p.delay(false);
            if mute_vocal || clip == "hurt" {
                return None;
            }
            let i = p.voice(random_float());
            Some((i, p.voices[i]))
        });
        let transition = if name == "cindervane" {
            state.cindervane_flight_transition(
                view.on_ground,
                cindervane_launch,
                clip == "takeoff",
                cindervane_wet,
            )
        } else {
            state
                .on_ground
                .filter(|old| *old != view.on_ground)
                .map(|_| view.on_ground)
        };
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
        (voice, transition, swarm_voice)
    };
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
            ("cindervane" | "raevyx", true) => Some((1.0, 1.0)),
            ("cindervane", false) => Some((1.2, 1.0)),
            ("raevyx", false) if view.motion[1] > 0.08 => Some((1.2, 0.94 + random_float() * 0.12)),
            ("ignivorus", true) => Some((1.0, 1.0)),
            ("ignivorus", false) if view.motion[1] > 0.08 => Some((1.0, 1.0)),
            ("volitans", _) => Some((2.0, 1.0)),
            _ => None,
        };
        if let Some((volume, pitch)) = params
            && !juvenile
        {
            let suffix = if landed { "landed" } else { "takeoff" };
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cindervane_cues_launch_once_and_only_dry_touchdown() {
        let mut s = AudioState::default();
        assert_eq!(
            s.cindervane_flight_transition(true, false, false, false),
            None
        );
        assert_eq!(
            s.cindervane_flight_transition(true, true, true, false),
            Some(false)
        );
        assert_eq!(
            s.cindervane_flight_transition(false, true, true, false),
            None
        );
        assert_eq!(
            s.cindervane_flight_transition(false, false, false, false),
            None
        );
        assert_eq!(
            s.cindervane_flight_transition(true, false, false, false),
            Some(true)
        );
        assert_eq!(
            s.cindervane_flight_transition(true, false, false, false),
            None
        );
        assert_eq!(
            s.cindervane_flight_transition(false, false, false, false),
            None
        );
        assert_eq!(
            s.cindervane_flight_transition(true, false, false, true),
            None
        );
    }
    #[test]
    fn fire_body_loop_starts_and_stops_once_per_activation() {
        let mut state = AudioState::default();
        assert_eq!(state.fire_body_transition(false), None);
        assert_eq!(state.fire_body_transition(true), Some(true));
        assert_eq!(state.fire_body_transition(true), None);
        assert_eq!(state.fire_body_transition(false), Some(false));
        assert_eq!(state.fire_body_transition(false), None);
        assert_eq!(state.fire_body_transition(true), Some(true));
    }
    #[test]
    fn released_moving_durations() {
        assert_eq!(
            moving_duration("saintsdragons:varasuchus_grumble1"),
            Some(161)
        );
        assert_eq!(moving_duration("saintsdragons:raevyx_grumble_2"), Some(72));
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
    fn moop_hurt_uses_generic_sound() {
        assert_eq!(
            vocal("saintsdragons:moop", false).unwrap().0,
            "minecraft:entity.generic.hurt"
        );
    }
}
