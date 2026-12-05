//! EndermoshMusicDiscModule: native record playback using the released song.
//! End City weighted loot injection is tracked in #991.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn defaults() -> Result<Vec<u8>, RegistrationError> {
    let song = compound([
        (
            "sound_event",
            compound([("sound_id", Value::String("quark:music.endermosh".into()))]),
        ),
        (
            "description",
            compound([(
                "translate",
                Value::String("item.quark.music_disc_endermosh.desc".into()),
            )]),
        ),
        ("length_in_seconds", Value::Float(189.4)),
        ("comparator_output", Value::Int(14)),
    ]);
    fastnbt::to_bytes(&compound([
        ("id", Value::String("minecraft:music_disc_13".into())),
        (
            "components",
            compound([
                ("minecraft:jukebox_playable", song),
                ("minecraft:rarity", Value::String("rare".into())),
                ("minecraft:max_stack_size", Value::Int(1)),
            ]),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: "quark:music_disc_endermosh",
                display_name: "Music Disc",
                carrier: "minecraft:music_disc_13",
                model: "quark:item/music_disc_endermosh",
            },
            &defaults()?,
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_disc_defaults_match_released_song() {
        let Value::Compound(stack) = fastnbt::from_bytes(&defaults().unwrap()).unwrap() else {
            panic!("stack")
        };
        let Value::Compound(components) = &stack["components"] else {
            panic!("components")
        };
        let Value::Compound(song) = &components["minecraft:jukebox_playable"] else {
            panic!("song")
        };
        let release: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/quark/jukebox_song/endermosh.json"
        ))
        .unwrap();
        assert_eq!(components["minecraft:rarity"], Value::String("rare".into()));
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        assert_eq!(
            song["comparator_output"],
            Value::Int(release["comparator_output"].as_i64().unwrap() as i32)
        );
        assert_eq!(
            song["length_in_seconds"],
            Value::Float(release["length_in_seconds"].as_f64().unwrap() as f32)
        );
        assert_eq!(
            song["description"],
            compound([(
                "translate",
                Value::String(release["description"]["translate"].as_str().unwrap().into())
            )])
        );
        assert_eq!(
            song["sound_event"],
            compound([(
                "sound_id",
                Value::String(release["sound_event"]["sound_id"].as_str().unwrap().into())
            )])
        );
    }
}
