//! Alex's Mobs 1.22.9 insect and hummingbird registrations.
use moddedmc_api::{
    RegistrationError, Registry,
    items::{self, Item},
    mobs::{self, Mob},
};

pub const SPECIES: &[(&str, &str, &str, &[(&str, f64)])] = &[
    ("alexsmobs:hummingbird", "Hummingbird", "minecraft:parrot", &[
        ("minecraft:max_health", 4.), ("minecraft:flying_speed", 7.),
        ("minecraft:attack_damage", 0.), ("minecraft:movement_speed", 0.45_f32 as f64),
    ]),
    ("alexsmobs:fly", "Fly", "minecraft:bat", &[
        ("minecraft:max_health", 2.), ("minecraft:flying_speed", 0.8_f32 as f64),
        ("minecraft:attack_damage", 1.), ("minecraft:movement_speed", 0.25_f32 as f64),
    ]),
    ("alexsmobs:crimson_mosquito", "Crimson Mosquito", "minecraft:spider", &[
        ("minecraft:max_health", 10.), ("minecraft:follow_range", 32.),
        ("minecraft:armor", 0.), ("minecraft:attack_damage", 5.),
        ("minecraft:movement_speed", 0.25_f32 as f64),
    ]),
    ("alexsmobs:cockroach", "Cockroach", "minecraft:rabbit", &[
        ("minecraft:max_health", 6.), ("minecraft:movement_speed", 0.35_f32 as f64),
    ]),
    ("alexsmobs:leafcutter_ant", "Leafcutter Ant", "minecraft:rabbit", &[
        ("minecraft:max_health", 8.), ("minecraft:follow_range", 32.),
        ("minecraft:movement_speed", 0.25_f32 as f64), ("minecraft:attack_damage", 2.),
    ]),
];

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    let items = items::require().map_err(missing)?;
    // shortcut: stock carriers supply living actors; released flight, native
    // goal replacement, geometry and client assets are separate capabilities.
    for &(id, _, carrier, attributes) in SPECIES {
        mobs.add_mob(reg, &Mob { id, carrier, attributes })?;
    }
    for (id, display_name, model) in [
        ("alexsmobs:blood_sac", "Blood Sac", "minecraft:item/redstone"),
        ("alexsmobs:cockroach_wing_fragment", "Cockroach Wing Fragment", "minecraft:item/feather"),
        ("alexsmobs:cockroach_wing", "Cockroach Wing", "minecraft:item/phantom_membrane"),
        ("alexsmobs:cockroach_ootheca", "Cockroach Ootheca", "minecraft:item/cocoa_beans"),
    ] {
        items.add_item(reg, &Item { id, display_name, carrier: "minecraft:paper", model })?;
    }
    Ok(())
}
