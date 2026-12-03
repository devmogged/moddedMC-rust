mod blaze_enchanting;
mod blaze_forger;
mod blaze_fuel;
mod content;
mod disenchant;
mod drain_processing;
pub mod enchanting;
pub mod experience;
pub mod experience_hatch;
mod experience_lantern;
mod experience_materials;
pub mod grinding;
mod grindstone_machine;
mod hand_polishing;
mod hatch_controls;
mod legacy_enchantments;
mod printer;

moddedmc_api::export_mod!(content::EnchantmentIndustry);
