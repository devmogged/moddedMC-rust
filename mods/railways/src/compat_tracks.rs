//! Compatibility materials from the pinned Steam 'n' Rails release.
use moddedmc_api::{
    RegistrationError, Registry, block_physics,
    content::Content,
    items::{Item, Items},
    services::create_tracks::{StandardTrack, Tracks},
};

#[path = "compat_track_definitions.rs"]
mod definitions;

struct CompatTrack {
    id: &'static str,
    intermediate: &'static str,
    name: &'static str,
    intermediate_name: &'static str,
    model_prefix: &'static str,
}

pub(super) fn register(
    registry: &mut Registry<'_>,
    content: Content,
    physics: block_physics::BlockPhysics,
    items: Items,
    tracks: Tracks,
) -> Result<(), RegistrationError> {
    for row in definitions::TRACKS {
        let track = row
            .id
            .strip_prefix("railways:")
            .ok_or(RegistrationError::InvalidDefinition)?;
        let material = track
            .strip_prefix("track_")
            .ok_or(RegistrationError::InvalidDefinition)?;
        let intermediate = row
            .intermediate
            .strip_prefix("railways:")
            .ok_or(RegistrationError::InvalidDefinition)?;
        items.add_item(
            registry,
            &Item {
                id: row.intermediate,
                display_name: row.intermediate_name,
                carrier: "minecraft:paper",
                model: &format!("railways:item/{intermediate}"),
            },
        )?;
        let definition = StandardTrack {
            id: row.id,
            name: row.name,
            material: &format!("railways:{material}"),
            model_prefix: row.model_prefix,
            item_model: &format!("railways:item/{track}"),
        };
        tracks.register(registry, &definition)?;
        super::set_track_properties(content, physics, registry, row.id)?;
    }
    Ok(())
}
