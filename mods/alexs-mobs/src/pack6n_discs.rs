//! Alex's Mobs 1.22.9 records, using the native jukebox component.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

const DISCS: &[(&str, &str, f32)] = &[
    ("music_disc_thime", "LudoCrypt - Thime", 314.0),
    ("music_disc_daze", "LudoCrypt - Daze", 191.0),
];

fn object(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

fn defaults(path: &str, description: &str, seconds: f32) -> Result<Vec<u8>, RegistrationError> {
    let song = object([
        (
            "sound_event",
            object([("sound_id", Value::String(format!("alexsmobs:{path}")))]),
        ),
        ("description", Value::String(description.into())),
        ("length_in_seconds", Value::Float(seconds)),
        ("comparator_output", Value::Int(14)),
    ]);
    fastnbt::to_bytes(&object([
        ("id", Value::String("minecraft:music_disc_13".into())),
        (
            "components",
            object([
                ("minecraft:jukebox_playable", song),
                ("minecraft:rarity", Value::String("rare".into())),
                ("minecraft:max_stack_size", Value::Int(1)),
            ]),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(path, description, seconds) in DISCS {
        // shortcut: original record audio and textures require licensed assets.
        items.add_item(
            reg,
            &Item {
                id: &format!("alexsmobs:{path}"),
                display_name: "Music Disc",
                carrier: "minecraft:music_disc_13",
                model: "minecraft:item/music_disc_13",
            },
            &defaults(path, description, seconds)?,
        )?;
    }
    Ok(())
}
