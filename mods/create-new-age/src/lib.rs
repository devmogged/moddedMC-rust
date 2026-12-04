//! Create: New Age 1.2.0+mc1.21.1 (NeoForge).
//! Native electrical and thermal mechanics; see README and issue #68 for verification gaps.

pub mod config;
mod content;
pub mod electrical_network;
mod energising;
pub mod energising_recipes;
pub mod energy_storage;
pub mod generator_coil;
mod goggles;
mod lamp_post;
mod machines;
mod magnet_preview;
mod motors;
pub mod radiation;
mod stationary;
mod stirling_visual;
pub mod street_light;
mod thermal;
pub mod thermal_model;
pub mod topology;
mod value_settings;
mod wire_visuals;
pub mod wiring;

moddedmc_api::export_mod!(content::CreateNewAge);
