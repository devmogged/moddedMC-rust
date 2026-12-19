//! Generated post-match crafting selectors from the pinned release. Do not edit.
use moddedmc_api::crafting::{FinisherKind as K, ReleasedFinisher as F, ReleasedFinishers};

#[rustfmt::skip]
pub(crate) const RECIPES: &[F] = &[
    F::new("sophisticated-backpacks:advanced_alchemy_upgrade", &["sophisticatedbackpacks:alchemy_upgrade"], "sophisticatedbackpacks:advanced_alchemy_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_compacting_upgrade", &["sophisticatedbackpacks:compacting_upgrade"], "sophisticatedbackpacks:advanced_compacting_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_deposit_upgrade", &["sophisticatedbackpacks:deposit_upgrade"], "sophisticatedbackpacks:advanced_deposit_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_feeding_upgrade", &["sophisticatedbackpacks:feeding_upgrade"], "sophisticatedbackpacks:advanced_feeding_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_filter_upgrade", &["sophisticatedbackpacks:filter_upgrade"], "sophisticatedbackpacks:advanced_filter_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_jukebox_upgrade", &["sophisticatedbackpacks:jukebox_upgrade"], "sophisticatedbackpacks:advanced_jukebox_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_magnet_upgrade", &["sophisticatedbackpacks:advanced_pickup_upgrade"], "sophisticatedbackpacks:advanced_magnet_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_magnet_upgrade_from_basic", &["sophisticatedbackpacks:magnet_upgrade"], "sophisticatedbackpacks:advanced_magnet_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_mob_catcher_upgrade", &["sophisticatedbackpacks:mob_catcher_upgrade"], "sophisticatedbackpacks:advanced_mob_catcher_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_pickup_upgrade", &["sophisticatedbackpacks:pickup_upgrade"], "sophisticatedbackpacks:advanced_pickup_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_pump_upgrade", &["sophisticatedbackpacks:pump_upgrade"], "sophisticatedbackpacks:advanced_pump_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_refill_upgrade", &["sophisticatedbackpacks:refill_upgrade"], "sophisticatedbackpacks:advanced_refill_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_restock_upgrade", &["sophisticatedbackpacks:restock_upgrade"], "sophisticatedbackpacks:advanced_restock_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_tool_swapper_upgrade", &["sophisticatedbackpacks:tool_swapper_upgrade"], "sophisticatedbackpacks:advanced_tool_swapper_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:advanced_void_upgrade", &["sophisticatedbackpacks:void_upgrade"], "sophisticatedbackpacks:advanced_void_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:auto_blasting_upgrade", &["sophisticatedbackpacks:blasting_upgrade"], "sophisticatedbackpacks:auto_blasting_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:auto_smelting_upgrade", &["sophisticatedbackpacks:smelting_upgrade"], "sophisticatedbackpacks:auto_smelting_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:auto_smoking_upgrade", &["sophisticatedbackpacks:smoking_upgrade"], "sophisticatedbackpacks:auto_smoking_upgrade", K::CarryUpgrade),
    F::new("sophisticated-backpacks:magnet_upgrade", &["sophisticatedbackpacks:pickup_upgrade"], "sophisticatedbackpacks:magnet_upgrade", K::CarryUpgrade),
];

pub(crate) static FINISHERS: ReleasedFinishers = ReleasedFinishers::new(RECIPES);
