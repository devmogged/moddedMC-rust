pub mod blaze_automation;
mod blaze_cues;
mod blaze_display;
mod blaze_enchanting;
mod blaze_forger;
mod blaze_fuel;
mod classic_enchanting;
mod content;
mod disenchant;
mod drain_processing;
mod effective_enchantments;
pub mod enchanting;
pub mod experience;
pub mod experience_hatch;
mod experience_lantern;
mod experience_materials;
pub mod grinding;
mod grindstone_machine;
mod hand_polishing;
mod hatch_controls;
#[cfg(test)]
mod legacy_enchantments;
mod lightning_charge;
mod modern_registry;
mod printer;
mod printer_recipes;
mod processing_config;

moddedmc_api::export_mod!(content::EnchantmentIndustry);
