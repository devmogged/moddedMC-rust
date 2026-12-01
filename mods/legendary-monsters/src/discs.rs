//! The three jukebox records from the pinned Legendary Monsters 2.2.4 JAR.
//! Music playback is implemented by the vanilla jukebox; the sound events
//! resolve only when the server owner supplies the original licensed assets.

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{Item, ItemDefaults},
};

struct Disc {
    item: &'static str,
    sound: &'static str,
    seconds: f32,
    description: &'static str,
}

// Source: ModItems.java, ModSounds.java, jukebox_song/*.json and en_us.json
// in the 2026-10-23 release. The records are epic, nonstacking items with
// comparator strength 15; the descriptions are the original English strings.
const DISCS: &[Disc] = &[
    Disc {
        item: "music_disc_advance",
        sound: "cloud_golem_music",
        seconds: 176.0,
        description: "item.legendary_monsters.music_disc_advance.desc",
    },
    Disc {
        item: "music_disc_obliterator",
        sound: "obliterator_mono",
        seconds: 105.0,
        description: "item.legendary_monsters.music_disc_obliterator.desc",
    },
    Disc {
        item: "music_disc_possessed_paladin",
        sound: "possessed_paladin_mono",
        seconds: 121.0,
        description: "item.legendary_monsters.music_disc_possessed_paladin.desc",
    },
];

fn object(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn defaults(disc: &Disc) -> Result<Vec<u8>, RegistrationError> {
    let song = object([
        (
            "sound_event",
            object([(
                "sound_id",
                Value::String(format!("legendary_monsters:{}", disc.sound)),
            )]),
        ),
        (
            "description",
            object([("translate", Value::String(disc.description.to_owned()))]),
        ),
        ("length_in_seconds", Value::Float(disc.seconds)),
        ("comparator_output", Value::Int(15)),
    ]);
    let components = object([
        ("minecraft:jukebox_playable", song),
        ("minecraft:rarity", Value::String("epic".to_owned())),
        ("minecraft:max_stack_size", Value::Int(1)),
    ]);
    let stack = object([
        ("id", Value::String("minecraft:music_disc_13".to_owned())),
        ("components", components),
    ]);
    fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(items: ItemDefaults, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for disc in DISCS {
        items.add_item(
            registry,
            &Item {
                id: &format!("legendary_monsters:{}", disc.item),
                display_name: "Music Disc",
                carrier: "minecraft:music_disc_13",
                model: &format!("legendary_monsters:item/{}", disc.item),
            },
            &defaults(disc)?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn released_discs_are_nonstacking_epic_and_have_source_song_data() {
        assert_eq!(DISCS.len(), 3);
        for disc in DISCS {
            let nbt: HashMap<String, Value> =
                fastnbt::from_bytes(&defaults(disc).unwrap()).unwrap();
            assert_eq!(nbt["id"], Value::String("minecraft:music_disc_13".into()));
            let Value::Compound(components) = &nbt["components"] else {
                panic!("item components");
            };
            assert_eq!(components["minecraft:rarity"], Value::String("epic".into()));
            assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
            let Value::Compound(song) = &components["minecraft:jukebox_playable"] else {
                panic!("song component");
            };
            assert_eq!(song["comparator_output"], Value::Int(15));
            assert_eq!(song["length_in_seconds"], Value::Float(disc.seconds));
            assert_eq!(
                song["description"],
                object([("translate", Value::String(disc.description.to_owned()))])
            );
            assert_eq!(
                song["sound_event"],
                object([(
                    "sound_id",
                    Value::String(format!("legendary_monsters:{}", disc.sound))
                )])
            );
        }
    }
}
