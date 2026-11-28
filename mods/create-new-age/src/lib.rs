//! Create: New Age 1.2.0+mc1.21.1 (NeoForge).
//! Passive items, magnets, electrical connectors and wire blocks are registered.
//! Generator-coil and energy transport still need world integration.

mod content;
pub mod electrical_network;
pub mod energy_storage;
pub mod generator_coil;
mod lamp_post;
mod machines;
mod motors;
pub mod street_light;
pub mod topology;
pub mod wiring;

moddedmc_api::export_mod!(content::CreateNewAge);
