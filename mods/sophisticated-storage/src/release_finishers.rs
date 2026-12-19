//! Generated post-match crafting selectors from the pinned release. Do not edit.
use moddedmc_api::crafting::{FinisherKind as K, ReleasedFinisher as F, ReleasedFinishers};

#[rustfmt::skip]
pub(crate) const RECIPES: &[F] = &[
    F::new("sophisticatedstorage:advanced_alchemy_upgrade", &["sophisticatedstorage:alchemy_upgrade"], "sophisticatedstorage:advanced_alchemy_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_compacting_upgrade", &["sophisticatedstorage:compacting_upgrade"], "sophisticatedstorage:advanced_compacting_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_feeding_upgrade", &["sophisticatedstorage:feeding_upgrade"], "sophisticatedstorage:advanced_feeding_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_filter_upgrade", &["sophisticatedstorage:filter_upgrade"], "sophisticatedstorage:advanced_filter_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_hopper_upgrade", &["sophisticatedstorage:hopper_upgrade"], "sophisticatedstorage:advanced_hopper_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_jukebox_upgrade", &["sophisticatedstorage:jukebox_upgrade"], "sophisticatedstorage:advanced_jukebox_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_magnet_upgrade", &["sophisticatedstorage:advanced_pickup_upgrade"], "sophisticatedstorage:advanced_magnet_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_magnet_upgrade_from_basic", &["sophisticatedstorage:magnet_upgrade"], "sophisticatedstorage:advanced_magnet_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_pickup_upgrade", &["sophisticatedstorage:pickup_upgrade"], "sophisticatedstorage:advanced_pickup_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_pump_upgrade", &["sophisticatedstorage:pump_upgrade"], "sophisticatedstorage:advanced_pump_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:advanced_void_upgrade", &["sophisticatedstorage:void_upgrade"], "sophisticatedstorage:advanced_void_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:auto_blasting_upgrade", &["sophisticatedstorage:blasting_upgrade"], "sophisticatedstorage:auto_blasting_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:auto_smelting_upgrade", &["sophisticatedstorage:smelting_upgrade"], "sophisticatedstorage:auto_smelting_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:auto_smoking_upgrade", &["sophisticatedstorage:smoking_upgrade"], "sophisticatedstorage:auto_smoking_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:magnet_upgrade", &["sophisticatedstorage:pickup_upgrade"], "sophisticatedstorage:magnet_upgrade", K::CarryUpgrade),
    F::new("sophisticatedstorage:xp_pump_upgrade", &["sophisticatedstorage:advanced_pump_upgrade"], "sophisticatedstorage:xp_pump_upgrade", K::CarryUpgrade),
];

pub(crate) static FINISHERS: ReleasedFinishers = ReleasedFinishers::new(RECIPES);
