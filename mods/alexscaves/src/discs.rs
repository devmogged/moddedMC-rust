use fastnbt::{Value, nbt};
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
};

// ACItemRegistry assigns Nuclear green to Fusion and Sweet pink to Tasty.
const DISCS: &[(&str, &str, &str)] =
    &[("fusion", "Fusion", "green"), ("tasty", "Tasty", "#ff8acd")];

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(path, title, color) in DISCS {
        let disc = format!("music_disc_{path}");
        let song = format!("alexscaves:{path}");
        // Use the registered key so the client can hash the song during inventory clicks.
        let record = nbt!({
            "id": "minecraft:music_disc_13",
            "components": {
                "minecraft:max_stack_size": 1i32,
                "minecraft:item_name": { "text": "Music Disc", "color": color },
                "minecraft:jukebox_playable": { "song": song },
            },
        });
        let fragment = format!("disc_fragment_{path}");
        let lore = vec![nbt!({
            "text": format!("Music Disc - {title}"),
            "color": "gray",
            "italic": Value::Byte(0),
        })];
        let fragments = nbt!({
            "id": "minecraft:disc_fragment_5",
            "components": { "minecraft:lore": lore },
        });
        for (path, name, carrier, stack) in [
            (disc, "Music Disc", "minecraft:music_disc_13", record),
            (
                fragment,
                "Disc Fragment",
                "minecraft:disc_fragment_5",
                fragments,
            ),
        ] {
            let components =
                fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
            defaults.add_item(
                registry,
                &Item {
                    id: &format!("alexscaves:{path}"),
                    display_name: name,
                    carrier,
                    model: &format!("alexscaves:item/{path}"),
                },
                &components,
            )?;
        }
    }
    Ok(())
}
