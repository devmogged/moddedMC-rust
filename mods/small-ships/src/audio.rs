//! Optional original audio, selected only when the staged asset pack is installed.
use moddedmc_api::{
    InterfaceUnavailable,
    abi::SOUND_NEUTRAL,
    content::World,
    effects::Effects,
    entities::Entity,
    resources::{self, Resources},
};
use std::sync::OnceLock;

static RESOURCES: OnceLock<Resources> = OnceLock::new();
static AVAILABLE: OnceLock<bool> = OnceLock::new();
const MANIFEST: &str = "smallships:client_audio/sounds.0.bin";

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = RESOURCES.set(resources::require()?);
    Ok(())
}

fn complete_manifest(bytes: &[u8]) -> bool {
    let Ok(events) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    [
        "cannon_shot",
        "ship_hit",
        "sail_hit",
        "soft_hit",
        "sail_move",
        "sail_pull",
    ]
    .iter()
    .all(|event| {
        let count = if event.starts_with("sail_") && *event != "sail_hit" {
            1
        } else {
            5
        };
        events[*event]["sounds"].as_array().is_some_and(|sounds| {
            sounds.len() == count
                && sounds.iter().enumerate().all(|(i, sound)| {
                    let name = if count == 1 {
                        format!("smallships:entity/ship/{event}")
                    } else {
                        format!("smallships:entity/ship/{event}_{}", i + 1)
                    };
                    sound["name"].as_str() == Some(name.as_str())
                })
        })
    })
}

fn available() -> bool {
    let Some(resources) = RESOURCES.get().filter(|r| r.generation() != 0) else {
        return false;
    };
    *AVAILABLE.get_or_init(|| {
        resources
            .read(MANIFEST)
            .is_some_and(|data| complete_manifest(&data))
    })
}

pub fn cannon_sound() -> &'static str {
    cannon_event(available())
}

pub fn damage_sound(mast: bool) -> &'static str {
    match (available(), mast) {
        (true, true) => "smallships:sail_hit",
        (true, false) => "smallships:ship_hit",
        (false, true) => "minecraft:block.wool.break",
        (false, false) => "minecraft:block.wood.hit",
    }
}

fn cannon_event(original: bool) -> &'static str {
    if original {
        "smallships:cannon_shot"
    } else {
        "minecraft:entity.generic.explode"
    }
}

fn sail_event(state: u8) -> (&'static str, f32, f32) {
    if state == 0 {
        ("smallships:sail_pull", 10., 1.)
    } else {
        (
            "smallships:sail_move",
            15.,
            (1.4 - f32::from(state) / 5.).max(0.5),
        )
    }
}

pub fn sail(effects: Effects, world: World<'_>, entity: Entity<'_>, state: u8) {
    if available()
        && let Some(view) = entity.view()
    {
        let (event, volume, pitch) = sail_event(state);
        effects.play_sound(world, view.position, event, SOUND_NEUTRAL, volume, pitch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_cues_and_stock_fallback() {
        assert_eq!(cannon_event(false), "minecraft:entity.generic.explode");
        assert_eq!(cannon_event(true), "smallships:cannon_shot");
        assert_eq!(sail_event(0), ("smallships:sail_pull", 10., 1.));
        for (state, pitch) in [(1, 1.2), (2, 1.), (3, 0.8), (4, 0.6)] {
            let (event, volume, actual) = sail_event(state);
            assert_eq!((event, volume), ("smallships:sail_move", 15.));
            assert!((actual - pitch).abs() < 0.0001);
        }
        assert!(!complete_manifest(b"{}"));
        assert!(!complete_manifest(b"invalid"));
    }

    #[test]
    fn complete_release_manifest_is_required() {
        let mut events = serde_json::Map::new();
        for name in ["cannon_shot", "ship_hit", "sail_hit", "soft_hit"] {
            events.insert(
                name.into(),
                serde_json::json!({"sounds": (1..=5).map(|i|
                serde_json::json!({"name": format!("smallships:entity/ship/{name}_{i}")}))
                .collect::<Vec<_>>() }),
            );
        }
        for name in ["sail_move", "sail_pull"] {
            events.insert(
                name.into(),
                serde_json::json!({"sounds": [{"name": format!("smallships:entity/ship/{name}")}]}),
            );
        }
        assert!(complete_manifest(&serde_json::to_vec(&events).unwrap()));
        events.remove("cannon_shot");
        assert!(!complete_manifest(&serde_json::to_vec(&events).unwrap()));
    }
}
