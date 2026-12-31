//! Create: New Age 1.2.0+mc1.21.1 (NeoForge).
//! Native electrical and thermal mechanics; see README and issue #68 for verification gaps.

mod config;
mod content;
mod electrical_network;
mod energising;
mod energising_recipes;
mod energy_storage;
mod generator_coil;
mod goggles;
mod lamp_post;
mod machines;
mod magnet_preview;
mod motors;
mod radiation;
mod release_effect_definitions;
mod release_layouts;
mod release_machine_owners;
mod release_machine_recipes;
mod release_materials;
mod release_models;
mod release_saved_fields;
mod release_settings;
mod release_simple_terrain;
mod release_stress;
mod stationary;
mod stirling_visual;
mod street_light;
mod thermal;
mod thermal_model;
mod topology;
mod value_settings;
mod wire_visuals;
mod wiring;

moddedmc_api::export_mod!(content::CreateNewAge);
