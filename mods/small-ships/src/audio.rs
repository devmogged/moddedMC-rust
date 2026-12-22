//! Optional original audio, selected only when the staged asset pack is installed.
use moddedmc_api::{
    InterfaceUnavailable,
    abi::SOUND_NEUTRAL,
    content::World,
    effects::Effects,
    entities::Entity,
    resources::{self, RecipeCache, Resources},
};
use std::sync::OnceLock;

static RESOURCES: OnceLock<Resources> = OnceLock::new();
static AVAILABLE: RecipeCache<bool> = RecipeCache::new();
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
    let Some(&resources) = RESOURCES.get() else {
        return false;
    };
    // A reload can replace the published sound marker. Cache both positive and
    // negative lookups only for the generation in which they completed.
    AVAILABLE
        .current(resources, |resources| {
            Some(
                resources
                    .read(MANIFEST)
                    .is_some_and(|data| complete_manifest(&data)),
            )
        })
        .is_some_and(|(_, present)| *present)
}

pub fn cannon_sound() -> &'static str {
    cannon_event(available())
}

pub fn damage_sound(mast: bool) -> &'static str {
    damage_event(available(), mast)
}

fn damage_event(original: bool, mast: bool) -> &'static str {
    match (original, mast) {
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
    use serde_json::{Map, Value, json};

    fn staged_manifest() -> Value {
        let mut events = Map::new();
        for event in ["cannon_shot", "ship_hit", "sail_hit", "soft_hit"] {
            let variants = (1..=5)
                .map(|variant| json!({ "name": format!("smallships:entity/ship/{event}_{variant}") }))
                .collect::<Vec<_>>();
            events.insert(event.to_owned(), json!({ "sounds": variants }));
        }
        for event in ["sail_pull", "sail_move"] {
            events.insert(
                event.to_owned(),
                json!({ "sounds": [{ "name": format!("smallships:entity/ship/{event}") }] }),
            );
        }
        Value::Object(events)
    }

    #[test]
    fn original_cannon_and_damage_cues_need_the_complete_manifest() {
        let original = staged_manifest();
        let present = complete_manifest(&serde_json::to_vec(&original).unwrap());
        assert!(present);
        assert_eq!(cannon_event(present), "smallships:cannon_shot");
        assert_eq!(damage_event(present, false), "smallships:ship_hit");
        assert_eq!(damage_event(present, true), "smallships:sail_hit");

        let mut missing_variant = original.clone();
        missing_variant["ship_hit"]["sounds"]
            .as_array_mut()
            .unwrap()
            .pop();
        let mut wrong_name = original;
        wrong_name["cannon_shot"]["sounds"][0]["name"] = json!("smallships:entity/ship/ship_hit_1");
        for data in [
            serde_json::to_vec(&missing_variant).unwrap(),
            serde_json::to_vec(&wrong_name).unwrap(),
            Vec::new(),
        ] {
            let present = complete_manifest(&data);
            assert!(!present);
            assert_eq!(cannon_event(present), "minecraft:entity.generic.explode");
            assert_eq!(damage_event(present, false), "minecraft:block.wood.hit");
            assert_eq!(damage_event(present, true), "minecraft:block.wool.break");
        }
    }
}
