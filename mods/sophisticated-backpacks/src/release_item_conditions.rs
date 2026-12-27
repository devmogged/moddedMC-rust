//! Item-enabled recipe aliases for Sophisticated Backpacks.
//! Existing 26.3-3.26.24.2271 map plus the selected locked .2294 sleeping dye condition.
//! The operand is the released item ID; the locator is the actual packaged recipe namespace.

use moddedmc_recipe_conditions::sophisticated::GateSet;

#[rustfmt::skip]
const RELEASE_NAMESPACE: &[(&str, &[&str])] = &[
    ("sophisticatedbackpacks:alchemy_upgrade", &["alchemy_upgrade"]),
    ("sophisticatedbackpacks:anvil_upgrade", &["anvil_upgrade"]),
    ("sophisticatedbackpacks:auto_blasting_upgrade", &["auto_blasting_upgrade_from_auto_smelting_upgrade"]),
    ("sophisticatedbackpacks:auto_smoking_upgrade", &["auto_smoking_upgrade_from_auto_smelting_upgrade"]),
    ("sophisticatedbackpacks:backpack", &["backpack"]),
    ("sophisticatedbackpacks:battery_upgrade", &["battery_upgrade"]),
    ("sophisticatedbackpacks:blasting_upgrade", &["blasting_upgrade", "blasting_upgrade_from_smelting_upgrade"]),
    ("sophisticatedbackpacks:compacting_upgrade", &["compacting_upgrade"]),
    ("sophisticatedbackpacks:crafting_upgrade", &["crafting_upgrade"]),
    ("sophisticatedbackpacks:deposit_upgrade", &["deposit_upgrade"]),
    ("sophisticatedbackpacks:everlasting_upgrade", &["everlasting_upgrade"]),
    ("sophisticatedbackpacks:feeding_upgrade", &["feeding_upgrade"]),
    ("sophisticatedbackpacks:filter_upgrade", &["filter_upgrade"]),
    ("sophisticatedbackpacks:inception_upgrade", &["inception_upgrade"]),
    ("sophisticatedbackpacks:jukebox_upgrade", &["jukebox_upgrade"]),
    ("sophisticatedbackpacks:mob_catcher_upgrade", &["mob_catcher_upgrade"]),
    ("sophisticatedbackpacks:pickup_upgrade", &["pickup_upgrade"]),
    ("sophisticatedbackpacks:pump_upgrade", &["pump_upgrade"]),
    ("sophisticatedbackpacks:refill_upgrade", &["refill_upgrade"]),
    ("sophisticatedbackpacks:restock_upgrade", &["restock_upgrade"]),
    ("sophisticatedbackpacks:smelting_upgrade", &["smelting_upgrade"]),
    ("sophisticatedbackpacks:smithing_upgrade", &["smithing_upgrade"]),
    ("sophisticatedbackpacks:smoking_upgrade", &["smoking_upgrade", "smoking_upgrade_from_smelting_upgrade"]),
    ("sophisticatedbackpacks:stack_downgrade_tier_1", &["stack_downgrade_tier_1"]),
    ("sophisticatedbackpacks:stack_downgrade_tier_2", &["stack_downgrade_tier_2"]),
    ("sophisticatedbackpacks:stack_downgrade_tier_3", &["stack_downgrade_tier_3"]),
    ("sophisticatedbackpacks:stack_upgrade_omega_tier", &["stack_upgrade_omega_tier"]),
    ("sophisticatedbackpacks:stack_upgrade_starter_tier", &["stack_upgrade_starter_tier"]),
    ("sophisticatedbackpacks:stack_upgrade_starter_tier_to_tier_1_conversion", &["stack_upgrade_starter_tier_to_tier_1_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_starter_tier_to_tier_2_conversion", &["stack_upgrade_starter_tier_to_tier_2_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_starter_tier_to_tier_3_conversion", &["stack_upgrade_starter_tier_to_tier_3_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_starter_tier_to_tier_4_conversion", &["stack_upgrade_starter_tier_to_tier_4_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_1", &["stack_upgrade_tier_1", "stack_upgrade_tier_1_from_starter"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_1_to_tier_2_conversion", &["stack_upgrade_tier_1_to_tier_2_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_1_to_tier_3_conversion", &["stack_upgrade_tier_1_to_tier_3_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_1_to_tier_4_conversion", &["stack_upgrade_tier_1_to_tier_4_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_2", &["stack_upgrade_tier_2"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_2_to_tier_3_conversion", &["stack_upgrade_tier_2_to_tier_3_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_2_to_tier_4_conversion", &["stack_upgrade_tier_2_to_tier_4_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_3", &["stack_upgrade_tier_3"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_3_to_tier_4_conversion", &["stack_upgrade_tier_3_to_tier_4_conversion"]),
    ("sophisticatedbackpacks:stack_upgrade_tier_4", &["stack_upgrade_tier_4"]),
    ("sophisticatedbackpacks:stonecutter_upgrade", &["stonecutter_upgrade"]),
    ("sophisticatedbackpacks:tank_upgrade", &["tank_upgrade"]),
    ("sophisticatedbackpacks:tool_swapper_upgrade", &["tool_swapper_upgrade"]),
    ("sophisticatedbackpacks:upgrade_base", &["upgrade_base"]),
    ("sophisticatedbackpacks:void_upgrade", &["void_upgrade"]),
    ("sophisticatedbackpacks:xp_pump_upgrade", &["xp_pump_upgrade"]),
];

#[rustfmt::skip]
const NATIVE_CRAFTING_NAMESPACE: &[(&str, &[&str])] = &[
    ("sophisticatedbackpacks:advanced_alchemy_upgrade", &["advanced_alchemy_upgrade"]),
    ("sophisticatedbackpacks:advanced_compacting_upgrade", &["advanced_compacting_upgrade"]),
    ("sophisticatedbackpacks:advanced_deposit_upgrade", &["advanced_deposit_upgrade"]),
    ("sophisticatedbackpacks:advanced_feeding_upgrade", &["advanced_feeding_upgrade"]),
    ("sophisticatedbackpacks:advanced_filter_upgrade", &["advanced_filter_upgrade"]),
    ("sophisticatedbackpacks:advanced_jukebox_upgrade", &["advanced_jukebox_upgrade"]),
    ("sophisticatedbackpacks:advanced_magnet_upgrade", &["advanced_magnet_upgrade", "advanced_magnet_upgrade_from_basic"]),
    ("sophisticatedbackpacks:advanced_mob_catcher_upgrade", &["advanced_mob_catcher_upgrade"]),
    ("sophisticatedbackpacks:advanced_pickup_upgrade", &["advanced_pickup_upgrade"]),
    ("sophisticatedbackpacks:advanced_pump_upgrade", &["advanced_pump_upgrade"]),
    ("sophisticatedbackpacks:advanced_refill_upgrade", &["advanced_refill_upgrade"]),
    ("sophisticatedbackpacks:advanced_restock_upgrade", &["advanced_restock_upgrade"]),
    ("sophisticatedbackpacks:advanced_tool_swapper_upgrade", &["advanced_tool_swapper_upgrade"]),
    ("sophisticatedbackpacks:advanced_void_upgrade", &["advanced_void_upgrade"]),
    ("sophisticatedbackpacks:auto_blasting_upgrade", &["auto_blasting_upgrade"]),
    ("sophisticatedbackpacks:auto_smelting_upgrade", &["auto_smelting_upgrade"]),
    ("sophisticatedbackpacks:auto_smoking_upgrade", &["auto_smoking_upgrade"]),
    ("sophisticatedbackpacks:copper_backpack", &["copper_backpack"]),
    ("sophisticatedbackpacks:diamond_backpack", &["diamond_backpack"]),
    ("sophisticatedbackpacks:gold_backpack", &["gold_backpack"]),
    ("sophisticatedbackpacks:iron_backpack", &["iron_backpack", "iron_backpack_from_copper"]),
    ("sophisticatedbackpacks:magnet_upgrade", &["magnet_upgrade"]),
    ("sophisticatedbackpacks:sleeping_upgrade", &["dye_sleeping_upgrade", "sleeping_upgrade"]),
];

pub(crate) const ITEM_ENABLED: &[GateSet<'_>] = &[
    GateSet::new("sophisticatedbackpacks", RELEASE_NAMESPACE),
    GateSet::new("sophisticated-backpacks", NATIVE_CRAFTING_NAMESPACE),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeping_dye_is_gated_by_the_existing_upgrade_operand() {
        let aliases = NATIVE_CRAFTING_NAMESPACE.iter().find_map(|(id, recipes)| {
            (*id == "sophisticatedbackpacks:sleeping_upgrade").then_some(*recipes)
        });
        assert_eq!(
            aliases,
            Some(&["dye_sleeping_upgrade", "sleeping_upgrade"][..])
        );
        assert!(
            RELEASE_NAMESPACE
                .iter()
                .all(|(_, names)| !names.contains(&"dye_sleeping_upgrade"))
        );
    }
}
