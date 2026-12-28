//! Wraiths borrow zombie movement, but only a direct player hit unlocks their targets.
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::SOUND_HOSTILE,
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity, EntityChange},
    equipment::SpawnRandom,
    mob_ai,
    mobs::{self, MobPart},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    WRAITH,
    shared::{self, HOST, Host},
};
use crate::world_generation::JavaRandom;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Voice {
    idle_sound: String,
    hurt_sound: String,
    death_sound: String,
}

impl Voice {
    fn parse(value: &str) -> Option<Self> {
        // Java String.split drops trailing empty fields before checking the arity.
        let mut parts = value.trim_end_matches('|').split('|');
        let mut sound = || {
            let key = parts.next()?;
            if key.is_empty() || key.contains(':') {
                Some(key.to_owned())
            } else {
                Some(format!("minecraft:{key}"))
            }
        };
        let voice = Self {
            idle_sound: sound()?,
            hurt_sound: sound()?,
            death_sound: sound()?,
        };
        parts.next().is_none().then_some(voice)
    }
}

fn defaults() -> Vec<Voice> {
    let mut voices: Vec<_> = [
        "sheep",
        "cow",
        "pig",
        "chicken",
        "horse",
        "cat",
        "wolf",
        "villager",
        "polar_bear",
        "zombie",
        "skeleton",
        "spider",
        "creeper",
        "enderman",
        "zombified_piglin",
        "witch",
        "blaze",
        "llama",
    ]
    .into_iter()
    .map(|mob| Voice {
        idle_sound: if mob == "creeper" {
            String::new()
        } else {
            format!("minecraft:entity.{mob}.ambient")
        },
        hurt_sound: format!("minecraft:entity.{mob}.hurt"),
        death_sound: format!("minecraft:entity.{mob}.death"),
    })
    .collect();
    voices.extend(
        [
            "|quark:entity.stoneling.cry|quark:entity.stoneling.die",
            "entity.frog.ambient|entity.frog.hurt|entity.frog.death",
        ]
        .into_iter()
        .filter_map(Voice::parse),
    );
    voices
}

static VOICES: OnceLock<Vec<Voice>> = OnceLock::new();

struct Live {
    voice: Arc<Voice>,
    aggroed: bool,
    ambient: i32,
    phase: [i32; 3],
}

type Instances = BTreeMap<(usize, i32), Live>;
static LIVE: Mutex<Instances> = Mutex::new(BTreeMap::new());

fn instances() -> MutexGuard<'static, Instances> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::DamageAccepted)?;
    mob_ai::require_target_veto()?.require_active_filter()?;
    mobs::require_environment()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>, config: &Value) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(invalid)?;
    let voices: Vec<_> = config["wraithSounds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| Voice::parse(s.as_str()?))
        .collect();
    VOICES
        .set(if voices.is_empty() {
            defaults()
        } else {
            voices
        })
        .map_err(|_| RegistrationError::DuplicateId)?;
    shared::register_tick(reg, WRAITH)?;
    host.mobs.on_spawn_context(reg, WRAITH, spawned)?;
    mobs::require_environment()
        .map_err(|_| invalid)?
        .set_fire_immune(reg, WRAITH)?;
    host.effects
        .mob_sounds(reg, WRAITH, "", "", "", "minecraft:entity.zombie.step")?;
    Ok(())
}

pub(super) fn can_target(world: World<'_>, mob: Entity<'_>) -> bool {
    instances()
        .get(&(world.id(), mob.id()))
        .is_some_and(|v| v.aggroed)
}

fn spawned(_: World<'_>, mob: Entity<'_>, _: u32, mut random: SpawnRandom<'_>) {
    if let (Some(host), Some(voices)) = (HOST.get(), VOICES.get())
        && let Some(i) = random.below(voices.len() as u32)
        && let Ok(bytes) = fastnbt::to_bytes(&voices[i as usize])
    {
        host.mobs.set_state(mob, &bytes);
    }
}

fn ensure(host: &Host, world: World<'_>, mob: Entity<'_>) -> Option<()> {
    let key = (world.id(), mob.id());
    if instances().contains_key(&key) {
        return Some(());
    }
    let data = host.mobs.state(mob)?;
    let voice: Voice = if data.is_empty() {
        let choices = VOICES.get()?;
        let choice = &choices[world.random_int(choices.len() as i32)? as usize];
        let bytes = fastnbt::to_bytes(choice).ok()?;
        host.mobs.set_state(mob, &bytes).then_some(())?;
        choice.clone()
    } else {
        fastnbt::from_bytes(&data).ok()?
    };
    let mut rng = JavaRandom::new(i64::from(mob.id()));
    let phase = [10_000_000, 6_000_000, 8_000_000].map(|limit| rng.next_int(limit));
    instances().entry(key).or_insert(Live {
        voice: Arc::new(voice),
        aggroed: false,
        ambient: 0,
        phase,
    });
    Some(())
}

fn play(host: &Host, world: World<'_>, mob: Entity<'_>, key: &str) {
    if !key.is_empty()
        && let Some(view) = mob.view()
    {
        let pitch = 0.75 + world.random_float().unwrap_or_default() * 0.1;
        host.effects
            .play_sound(world, view.position, key, SOUND_HOSTILE, 1., pitch);
    }
}

pub(super) fn hurt(world: World<'_>, mob: Entity<'_>) {
    let Some(host) = HOST.get() else { return };
    if mob.flags() & ENTITY_ALIVE == 0 || ensure(host, world, mob).is_none() {
        return;
    }
    let direct_player = host.ai.damage_source().and_then(|(_, direct)| {
        host.entities
            .with_entity(world, direct, |source| source.as_player().is_some())
    }) == Some(true);
    let voice = {
        let mut live = instances();
        let Some(state) = live.get_mut(&(world.id(), mob.id())) else {
            return;
        };
        state.aggroed |= direct_player;
        state.ambient = -80;
        state.voice.clone()
    };
    play(host, world, mob, &voice.hurt_sound);
}

pub(super) fn strike(mob: Entity<'_>, victim: Entity<'_>) {
    victim.add_effect("minecraft:slowness", 60, 1, false, true);
    if let (Some(from), Some(to)) = (mob.view(), victim.view()) {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: recoil(
                from.position[0] - to.position[0],
                from.position[2] - to.position[2],
            ),
            ..EntityChange::default()
        });
    }
}

fn recoil(dx: f64, dz: f64) -> [f64; 3] {
    let distance = dx.hypot(dz);
    if distance < 1.0e-4 {
        return [0., 0.85, 0.];
    }
    let scale = 0.85 / 1.0_f64.hypot(0.5);
    [dx / distance * scale, 0.5 * scale, dz / distance * scale]
}

pub(super) fn tick(host: &Host, world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 || ensure(host, world, mob).is_none() {
        return;
    }
    let (Some(view), Some(age)) = (mob.view(), mob.age()) else {
        return;
    };
    let roll = world.random_int(1000).unwrap_or(1000);
    let (phase, ambient) = {
        let mut live = instances();
        let Some(state) = live.get_mut(&(world.id(), mob.id())) else {
            return;
        };
        let sound = if roll < state.ambient {
            state.ambient = -80;
            Some(state.voice.clone())
        } else {
            state.ambient += 1;
            None
        };
        (state.phase, sound)
    };
    if let Some(voice) = ambient {
        play(host, world, mob, &voice.idle_sound);
    }
    let [t, t2, t3] = phase.map(|offset| age as f32 + offset as f32);
    let sway = (t / 16.).sin() * 0.1;
    let mut main = MobPart::new("main");
    main.rotation = [sway - 0.3, (t2 / 20.).sin() * 0.12, (t3 / 12.).sin() * 0.07];
    main.translation = [0., (sway - 0.25) * 16., -1.6];
    let mut arms = MobPart::new("arms");
    arms.rotation[0] = (t2 / 22.).sin() * 0.15;
    host.parts.set_parts(world, mob, &[main, arms]);
    let random = || world.random_double().unwrap_or(0.5);
    let [x, y, z] = view.position;
    let x = x + random() - 0.5;
    let z = z + random() - 0.5;
    host.effects.particles(
        world,
        "minecraft:mycelium",
        [x, y + random() * 2.35 - 0.2, z],
        [0.; 3],
        0.,
        1,
    );
    if random() < 0.1 {
        host.effects
            .particles(world, "minecraft:soul", [x, y + 0.1, z], [0.; 3], 0., 1);
    }
}

pub(super) fn death(world: World<'_>, mob: Entity<'_>) {
    let Some(host) = HOST.get() else { return };
    ensure(host, world, mob);
    let removed = instances().remove(&(world.id(), mob.id()));
    if let Some(state) = removed {
        play(host, world, mob, &state.voice.death_sound);
    }
}

pub(super) fn clean_up(world: World<'_>) {
    let Some(host) = HOST.get() else { return };
    let id = world.id();
    let ids: Vec<_> = instances()
        .range((id, i32::MIN)..=(id, i32::MAX))
        .map(|(&(.., mob), _)| mob)
        .collect();
    for mob in ids {
        if host.entities.with_entity(world, mob, |_| ()).is_none() {
            instances().remove(&(id, mob));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Voice;

    #[test]
    fn voice_definitions_ignore_only_trailing_delimiters() {
        for suffix in ["", "|", "|||"] {
            let voice = Voice::parse(&format!("sample:idle|hurt|sample:death{suffix}")).unwrap();
            assert_eq!(voice.idle_sound, "sample:idle");
            assert_eq!(voice.hurt_sound, "minecraft:hurt");
            assert_eq!(voice.death_sound, "sample:death");
        }
    }

    #[test]
    fn voice_definitions_preserve_leading_and_interior_empty_fields() {
        let voice = Voice::parse("||sample:death||").unwrap();
        assert!(voice.idle_sound.is_empty());
        assert!(voice.hurt_sound.is_empty());
        assert_eq!(voice.death_sound, "sample:death");
        let voice = Voice::parse("|sample:hurt|sample:death").unwrap();
        assert!(voice.idle_sound.is_empty());
        assert_eq!(voice.hurt_sound, "sample:hurt");
    }

    #[test]
    fn voice_definitions_refuse_other_field_counts() {
        for value in [
            "",
            "|",
            "|||",
            "sample:idle|sample:hurt",
            "sample:idle|sample:hurt|",
            "sample:idle|sample:hurt||",
            "sample:idle|sample:hurt||sample:death",
            "sample:idle|sample:hurt|sample:death|extra",
        ] {
            assert!(Voice::parse(value).is_none(), "{value}");
        }
    }
}
