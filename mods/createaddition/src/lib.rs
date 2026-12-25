//! Create Crafts & Additions, release neoforge-1.21.1-1.7.2, MIT.
//! Independent native add-on using Create's versioned kinetic service.

mod accumulator;
mod ambient;
mod amulet;
mod barbed_wire;
mod cake;
mod capacitor;
mod charging;
mod config;
mod content;
mod display_sources;
mod electricity;
mod energy_storage;
mod goggles;
mod item_charge;
mod liquid_burner;
mod machines;
mod portable_energy;
mod release_comparators;
mod release_damage_keys;
mod release_display_parts;
mod release_fluids;
mod release_item_catalog;
mod release_item_maps;
mod release_layouts;
mod release_machine_owners;
mod release_machine_recipes;
mod release_materials;
mod release_models;
mod release_saved_fields;
mod release_settings;
mod release_simple_terrain;
mod release_stress;
mod rolling_mill;
mod rolling_runtime;
mod rolling_visual;
mod servo;
mod shocking;
mod tesla;
mod threshold_observables;
mod wire_graph;
mod wire_runtime;
mod wire_settlement;
mod wire_visuals;
mod wrench;

moddedmc_api::export_mod!(content::CreateAddition);
