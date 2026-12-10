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
