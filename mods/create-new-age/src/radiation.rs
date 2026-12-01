//! Release 1.2.0 radiation policy and native persistent effect.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::{self, EffectCategory, EffectInstance, Effects, SOUND_PLAYERS},
    entities::{self, EntitiesExtension, Entity},
};
use rand::Rng;
use std::sync::OnceLock;

pub const ID: &str = "create_new_age:radiation_poisoning";
static EFFECTS: OnceLock<Effects> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let effects = effects::require()?;
    effects.require_custom_effects()?;
    effects.require_effect_flags()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Damage)?;
    let _ = EFFECTS.set(effects);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    EFFECTS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register_custom_effect(
            registry,
            ID,
            EffectCategory::Harmful,
            4781378,
            &[],
            effect_tick,
        )
}

fn effect_tick(world: World<'_>, entity: Entity<'_>, instance: EffectInstance) -> bool {
    let Some(effects) = EFFECTS.get() else {
        return false;
    };
    let Some(age) = entity.age() else {
        return true;
    };
    const NAUSEA: &str = "minecraft:nausea";
    const FATIGUE: &str = "minecraft:mining_fatigue";
    let mut rng = rand::rng();
    let actions = tick(
        crate::config::get(),
        i32::from(instance.amplifier),
        age,
        entity.type_id() == "minecraft:player",
        effects.effect_instance(entity, NAUSEA).map(|e| e.duration),
        effects.effect_instance(entity, FATIGUE).map(|e| e.duration),
        || rng.random(),
    );
    if let Some(pitch) = actions.geiger_pitch
        && let Some(view) = entity.view()
    {
        effects.play_sound(
            world,
            view.position.map(|v| v.floor() + 0.5),
            "create_new_age:geiger_counter",
            SOUND_PLAYERS,
            0.75,
            pitch,
        );
    }
    for (id, action) in [(NAUSEA, actions.nausea), (FATIGUE, actions.fatigue)] {
        if let Some((duration, amplifier)) = action {
            effects.add_effect_with_flags(
                entity,
                id,
                duration,
                amplifier as u8,
                false,
                false,
                false,
            );
        }
    }
    if let Some(damage) = actions.magic_damage {
        entity.hurt("minecraft:magic", damage);
    }
    true
}

#[derive(Debug, PartialEq)]
pub struct Tick {
    pub geiger_pitch: Option<f32>,
    pub nausea: Option<(i32, i32)>,
    pub fatigue: Option<(i32, i32)>,
    pub magic_damage: Option<f32>,
}

/// Release immunity applies to creative/spectator players and living entities
/// whose entire armor-slot iterator belongs to the hazmat tag.
pub fn resistant(
    creative_or_spectator: bool,
    armor_is_hazmat: impl IntoIterator<Item = bool>,
) -> bool {
    creative_or_spectator || armor_is_hazmat.into_iter().all(|piece| piece)
}

/// A filtered outline trace must report both the hit distance and whether the
/// hit position is tagged as radiation shielding (including a miss endpoint).
#[derive(Debug, Clone, Copy)]
pub struct TraceHit {
    pub distance: f64,
    pub shield: bool,
}

/// Test the six source faces in Java Direction.values() order. The caller
/// supplies the release's tag-filtered outline trace, not a collision ray.
pub fn exposed(
    block: [i32; 3],
    eye: [f64; 3],
    range: i32,
    mut shield_at: impl FnMut([i32; 3]) -> bool,
    mut trace: impl FnMut([f64; 3], [f64; 3]) -> Option<TraceHit>,
) -> bool {
    const FACES: [[i32; 3]; 6] = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ];
    for face in FACES {
        let adjacent = std::array::from_fn(|i| block[i].wrapping_add(face[i]));
        if shield_at(adjacent) {
            continue;
        }
        let start: [f64; 3] = std::array::from_fn(|i| block[i] as f64 + 0.5 + face[i] as f64 * 0.5);
        let delta: [f64; 3] = std::array::from_fn(|i| eye[i] - start[i]);
        let distance = delta.iter().map(|v| v * v).sum::<f64>().sqrt();
        if distance > range as f64 {
            continue;
        }
        let end = if distance < 1.0e-4 {
            start
        } else {
            std::array::from_fn(|i| start[i] + delta[i] / distance * distance.ceil())
        };
        if trace(start, end).is_some_and(|hit| hit.shield || hit.distance < distance) {
            continue;
        }
        return true;
    }
    false
}

pub fn tick(
    settings: &crate::config::Settings,
    amplifier: i32,
    entity_age: i32,
    player: bool,
    nausea_remaining: Option<i32>,
    fatigue_remaining: Option<i32>,
    mut random: impl FnMut() -> f32,
) -> Tick {
    let geiger_pitch = if settings.geiger && random() < 0.15 + amplifier as f32 * 0.10 && player {
        Some(0.95 + random() * 0.10)
    } else {
        None
    };
    Tick {
        geiger_pitch,
        nausea: (settings.nausea && nausea_remaining.is_none_or(|n| n < 100))
            .then_some((400, amplifier)),
        fatigue: fatigue_remaining
            .is_none_or(|n| n < 100)
            .then_some((300, amplifier.wrapping_add(1))),
        magic_damage: (entity_age % 40 == 0).then_some(1. + amplifier as f32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposure_uses_faces_and_rounded_trace_range() {
        assert!(resistant(true, [false; 4]));
        assert!(resistant(false, [true; 4]));
        assert!(!resistant(false, [true, true, false, true]));
        let east = [1, 0, 0];
        let eye = [3.25, 0.5, 0.5];
        assert!(exposed(
            [0; 3],
            eye,
            3,
            |p| p != east,
            |start, end| {
                assert_eq!(start, [1., 0.5, 0.5]);
                assert_eq!(end, [4., 0.5, 0.5]);
                None
            }
        ));
        assert!(!exposed(
            [0; 3],
            eye,
            2,
            |p| p != east,
            |_, _| panic!("out of range")
        ));
        assert!(!exposed(
            [0; 3],
            eye,
            3,
            |p| p != east,
            |_, _| Some(TraceHit {
                distance: 3.,
                shield: true
            })
        ));
        assert!(!exposed(
            [0; 3],
            eye,
            3,
            |_| true,
            |_, _| panic!("all faces blocked")
        ));
    }

    #[test]
    fn released_tick_thresholds() {
        let settings = crate::config::DEFAULT;
        let t = tick(&settings, 2, 40, true, Some(99), Some(100), || 0.);
        assert_eq!(t.geiger_pitch, Some(0.95));
        assert_eq!(t.nausea, Some((400, 2)));
        assert_eq!(t.fatigue, None);
        assert_eq!(t.magic_damage, Some(3.));
        let t = tick(&settings, 2, 39, false, Some(100), None, || 0.);
        assert_eq!(t.geiger_pitch, None);
        assert_eq!(t.nausea, None);
        assert_eq!(t.fatigue, Some((300, 3)));
        assert_eq!(t.magic_damage, None);
    }
}
