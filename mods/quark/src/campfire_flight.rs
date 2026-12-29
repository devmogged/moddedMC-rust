//! Quark 4.1-490 CampfiresBoostElytraModule.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, World, WorldExtension},
    entities::{self, Entities, EntitiesExtension, EntityChange},
    tags::{self, Tags},
};

struct Config {
    entities: Entities,
    tags: Tags,
    strength: f64,
    max_speed: f64,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let config =
        std::fs::read_to_string(moddedmc_api::data_dir().join("campfires-boost-elytra.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .unwrap_or_default();
    if config["enabled"] == false {
        return Ok(());
    }
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Players,
        EntitiesExtension::Movement,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::Senses,
    ] {
        entities.require_extension(extension)?;
    }
    content.require_extension(WorldExtension::DescribeState)?;
    let _ = CONFIG.set(Config {
        entities,
        tags: tags::require()?,
        strength: config["boostStrength"].as_f64().unwrap_or(0.5),
        max_speed: config["maxSpeed"].as_f64().unwrap_or(1.0),
    });
    Ok(())
}

fn boost(height: i32, soul: bool, mut strength: f64) -> f64 {
    // The release scales back up over the last four blocks, starting at 25%.
    if height > 16 {
        strength -= strength * (1.0 - f64::from(height - 16) / 4.0);
    }
    if soul { strength * -1.5 } else { strength }
}

/// The original requires a CampfireBlock that also belongs to the effective
/// campfires tag. Keep the existing vanilla class approximation; a tagged
/// unrelated block still cannot become an elytra boost.
fn signal_kind(id: &str, properties: &str, tagged: impl FnOnce(&str) -> bool) -> Option<bool> {
    let soul = match id {
        "minecraft:campfire" => false,
        "minecraft:soul_campfire" => true,
        _ => return None,
    };
    if !tagged(id) {
        return None;
    }
    let mut values = properties.trim_end_matches(']').split(',');
    if !values.clone().any(|p| p == "lit=true") || !values.any(|p| p == "signal_fire=true") {
        return None;
    }
    Some(soul)
}

fn column(world: World<'_>, mut pos: Pos, strength: f64, tags: Tags) -> Option<f64> {
    let content = crate::CONTENT.get()?;
    for height in 0..=20 {
        let state = world.block_state(pos)?;
        let desc = content.describe_state(state)?;
        let (id, properties) = desc.split_once('[').unwrap_or((&desc, ""));
        match id {
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air" | "quark:grate" => {
                pos.y -= 1;
            }
            _ => {
                let soul = signal_kind(id, properties, |id| {
                    tags.contains("block", "minecraft:campfires", id)
                })?;
                return Some(boost(height, soul, strength));
            }
        }
    }
    None
}

pub(crate) fn tick(world: World<'_>) {
    let Some(config) = CONFIG.get() else {
        return;
    };
    for id in config.entities.players(world) {
        config.entities.with_entity(world, id, |player| {
            if player.player_fall_flying() != Some(true) {
                return;
            }
            // Client-authoritative flight updates known movement, not the last
            // impulse the server sent. Preserve the player's horizontal glide.
            let Some(mut motion) = player.player_fall_state().map(|s| s.movement) else {
                return;
            };
            if motion[1] >= config.max_speed {
                return;
            }
            let Some(view) = player.view() else {
                return;
            };
            let [x, y, z] = view.position.map(|v| v.floor() as i32);
            if let Some(delta) = column(world, Pos { x, y, z }, config.strength, config.tags) {
                motion[1] = (motion[1] + delta).min(config.max_speed);
                player.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{boost, signal_kind};

    #[test]
    fn signal_admission_requires_the_effective_tag_and_existing_campfire_flags() {
        let properties = "lit=true,signal_fire=true,waterlogged=false]";
        assert_eq!(
            signal_kind("minecraft:campfire", properties, |id| id
                == "minecraft:campfire"),
            Some(false)
        );
        assert_eq!(
            signal_kind("minecraft:soul_campfire", properties, |_| true),
            Some(true)
        );
        assert_eq!(
            signal_kind("minecraft:campfire", properties, |_| false),
            None
        );
        assert_eq!(
            signal_kind("minecraft:soul_campfire", properties, |_| false),
            None
        );
        assert_eq!(
            signal_kind("minecraft:campfire", "lit=false,signal_fire=true]", |_| {
                true
            }),
            None
        );
        assert_eq!(
            signal_kind("minecraft:campfire", "lit=true,signal_fire=false]", |_| {
                true
            }),
            None
        );
        assert_eq!(
            signal_kind("minecraft:stone", properties, |_| panic!("not a campfire")),
            None
        );
    }

    #[test]
    fn signal_column_uses_release_upper_band_and_soul_reversal() {
        assert_eq!(boost(16, false, 0.5), 0.5);
        assert_eq!(boost(17, false, 0.5), 0.125);
        assert_eq!(boost(19, true, 0.5), -0.5625);
        assert_eq!(boost(20, true, 0.5), -0.75);
    }
}
