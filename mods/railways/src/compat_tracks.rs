//! Optional track materials from Steam 'n' Rails, with their released mod gates.
use std::{fs, io::Read};

use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{self, Content},
    items::{Item, Items},
    resources,
    services::create_tracks::{Gauge, StandardTrack, Tracks},
};
use serde::Deserialize;

struct CompatTrack {
    dependency: &'static str,
    gauge: Gauge,
    material: &'static str,
    block: &'static str,
    name: &'static str,
    intermediate: &'static str,
    intermediate_name: &'static str,
    model_root: &'static str,
}

const TRACKS: &[CompatTrack] = include!("compat_tracks_catalog.rs");

#[derive(Default, Deserialize)]
struct CommonConfig {
    #[serde(default, rename = "registerMissingTracks")]
    register_missing_tracks: bool,
}

fn register_missing_tracks() -> bool {
    let Ok(file) = fs::File::open("config/railways-common.toml") else {
        return false;
    };
    let mut config = String::new();
    if file.take(64 * 1024).read_to_string(&mut config).is_err() {
        return false;
    }
    match toml::from_str::<CommonConfig>(&config) {
        Ok(config) => config.register_missing_tracks,
        Err(error) => {
            moddedmc_api::warn(&format!("Could not load railways-common.toml: {error}"));
            false
        }
    }
}

pub(super) fn register(
    registry: &mut Registry<'_>,
    tracks: Tracks,
    items: Items,
    content: Content,
    physics: BlockPhysics,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let force = register_missing_tracks();
    for track in TRACKS {
        if !force && resources.packaged_mod_present(track.dependency) != Some(true) {
            resources.disable_pack_item(registry, track.block)?;
            resources.disable_pack_item(registry, track.intermediate)?;
            continue;
        }
        let intermediate_model = format!(
            "railways:item/{}",
            track.intermediate.trim_start_matches("railways:")
        );
        items.add_item(
            registry,
            &Item {
                id: track.intermediate,
                display_name: track.intermediate_name,
                carrier: "minecraft:paper",
                model: &intermediate_model,
            },
        )?;
        let item_model = format!(
            "railways:item/{}",
            track.block.trim_start_matches("railways:")
        );
        let definition = StandardTrack {
            id: track.block,
            name: track.name,
            material: track.material,
            model_prefix: track.model_root,
            item_model: &item_model,
        };
        match track.gauge {
            Gauge::Standard => tracks.register(registry, &definition)?,
            gauge => tracks.register_gauged(registry, &definition, gauge, true)?,
        }
        super::set_track_properties(content, physics, registry, track.block)?;
    }
    Ok(())
}

pub(super) fn has_material(key: &str) -> bool {
    TRACKS.iter().any(|track| {
        track.material.strip_prefix("railways:") == Some(key)
            && content::require()
                .ok()
                .and_then(|content| content.state(track.block))
                .is_some()
    })
}
