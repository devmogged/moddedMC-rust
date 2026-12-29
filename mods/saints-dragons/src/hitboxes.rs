//! Native dimensions from 1.0.0c ModEntities, independent of the visual carrier.
use moddedmc_api::{RegistrationError, Registry};

const PELLUCIDA: &str = "saintsdragons:draconian_pellucida";

// The builder's default eye height is 85% of the registered height.
const SIZES: &[(&str, f32, f32, bool, bool)] = &[
    ("raevyx", 4.0, 4.75, true, false),
    ("stegonaut", 2.75, 2.0, true, false),
    ("cindervane", 2.5, 2.5, true, false),
    ("varasuchus", 4.5, 3.5, true, false),
    ("ignivorus", 8.0, 6.0, true, false),
    ("volitans", 5.0, 4.0, true, false),
    ("nulljaw", 1.2, 1.15, true, false),
    ("atroxiia", 3.2, 4.75, true, false),
    ("hakuguma", 2.5, 2.75, true, false),
    ("latcher", 1.75, 1.75, false, true),
    ("winged", 1.5, 1.5, false, true),
    ("whettled", 1.5, 1.5, false, true),
    ("moop", 0.7, 0.35, false, false),
    ("barbed_pagif", 0.85, 0.45, false, false),
    ("mossback", 0.75, 0.55, false, false),
    ("ivy_oleander", 0.6, 1.95, false, false),
    ("sylvestria", 3.0, 3.5, true, false),
];

pub(crate) fn adult_size(kind: &str) -> Option<(f64, f64)> {
    let name = kind.strip_prefix("saintsdragons:")?;
    SIZES
        .iter()
        .find(|row| row.0 == name)
        .map(|row| (f64::from(row.1), f64::from(row.2)))
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let entities = crate::ENTITIES
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for &(name, width, height, immovable, swarm) in SIZES {
        entities.mob_geometry(
            registry,
            &format!("saintsdragons:{name}"),
            [width, height, height * 0.85],
            immovable,
            if swarm { PELLUCIDA } else { "" },
        )?;
    }
    Ok(())
}
