//! EndermoshMusicDiscModule: native record playback and End City loot.
use std::{fs, io::ErrorKind};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    container_loot::{self, WeightedLootEntry, WeightedLootKind},
    items::{self, Item},
};

const DISC: &str = "quark:music_disc_endermosh";
const SONG: &str = "quark:endermosh";
const END_CITY_TREASURE: &str = "minecraft:chests/end_city_treasure";

struct Config {
    add_to_end_city_loot: bool,
    loot_weight: i32,
    loot_quality: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            add_to_end_city_loot: true,
            loot_weight: 5,
            loot_quality: 1,
        }
    }
}

impl Config {
    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut config = Self::default();
        for (key, value) in value.as_object()? {
            let number = || i32::try_from(value.as_i64()?).ok();
            match key.as_str() {
                "addToEndCityLoot" => config.add_to_end_city_loot = value.as_bool()?,
                "lootWeight" => config.loot_weight = number()?,
                "lootQuality" => config.loot_quality = number()?,
                _ => return None,
            }
        }
        Some(config)
    }

    fn load() -> Self {
        let path = moddedmc_api::data_dir().join("endermosh.json");
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error("quark: invalid endermosh.json; using release defaults");
                Self::default()
            }),
            Err(err) if err.kind() == ErrorKind::NotFound => Self::default(),
            Err(err) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read endermosh.json: {err}; using release defaults"
                ));
                Self::default()
            }
        }
    }
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    container_loot::require()?.require_weighted_entries()
}

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn defaults(song: &str) -> Result<Vec<u8>, RegistrationError> {
    // A direct song holder cannot be hashed by the Java client's inventory click codec.
    fastnbt::to_bytes(&compound([
        ("id", Value::String("minecraft:music_disc_13".into())),
        (
            "components",
            compound([
                (
                    "minecraft:jukebox_playable",
                    compound([("song", Value::String(song.into()))]),
                ),
                ("minecraft:rarity", Value::String("rare".into())),
                ("minecraft:max_stack_size", Value::Int(1)),
            ]),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(crate) fn register_disc(
    registry: &mut Registry<'_>,
    id: &str,
    display_name: &str,
    model: &str,
    song: &str,
) -> Result<(), RegistrationError> {
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id,
                display_name,
                carrier: "minecraft:music_disc_13",
                model,
            },
            &defaults(song)?,
        )
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    register_disc(
        registry,
        DISC,
        "Music Disc",
        "quark:item/music_disc_endermosh",
        SONG,
    )?;

    let config = Config::load();
    if config.add_to_end_city_loot {
        // Zeta's loot load event adds the entry to the existing first pool.
        container_loot::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_weighted_entry(
                registry,
                END_CITY_TREASURE,
                0,
                WeightedLootEntry {
                    kind: WeightedLootKind::Item {
                        id: DISC,
                        min_count: 1,
                        max_count: 1,
                    },
                    weight: config.loot_weight,
                    quality: config.loot_quality,
                },
            )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_disc_defaults_use_a_named_song_holder() {
        let Value::Compound(stack) = fastnbt::from_bytes(&defaults(SONG).unwrap()).unwrap() else {
            panic!("stack")
        };
        let Value::Compound(components) = &stack["components"] else {
            panic!("components")
        };
        assert_eq!(components["minecraft:rarity"], Value::String("rare".into()));
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        assert_eq!(
            components["minecraft:jukebox_playable"],
            compound([("song", Value::String("quark:endermosh".into()))])
        );
    }
}
