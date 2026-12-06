use moddedmc_api::{RegistrationError, Registry, items::ItemDefaults};

pub(super) fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for (id, name, profile) in [
        ("barbecue_stick", "Barbecue on a Stick", "BARBECUE_STICK"),
        ("chicken_sandwich", "Chicken Sandwich", "CHICKEN_SANDWICH"),
        ("hamburger", "Hamburger", "HAMBURGER"),
        ("bacon_sandwich", "Bacon Sandwich", "BACON_SANDWICH"),
        ("mutton_wrap", "Mutton Wrap", "MUTTON_WRAP"),
        ("stuffed_potato", "Stuffed Potato", "STUFFED_POTATO"),
        ("salmon_roll", "Salmon Roll", "SALMON_ROLL"),
        ("cod_roll", "Cod Roll", "COD_ROLL"),
        ("kelp_roll", "Kelp Roll", "KELP_ROLL"),
    ] {
        crate::register_food(defaults, registry, id, name, profile, None)?;
    }
    for (id, name, profile) in [
        ("fruit_salad", "Fruit Salad", "FRUIT_SALAD"),
        ("mixed_salad", "Mixed Salad", "MIXED_SALAD"),
        ("bacon_and_eggs", "Bacon and Eggs", "BACON_AND_EGGS"),
        (
            "roasted_mutton_chops",
            "Roasted Mutton Chops",
            "ROASTED_MUTTON_CHOPS",
        ),
        (
            "steak_and_potatoes",
            "Steak and Potatoes",
            "STEAK_AND_POTATOES",
        ),
        ("grilled_salmon", "Grilled Salmon", "GRILLED_SALMON"),
        ("roast_chicken", "Plate of Roast Chicken", "ROAST_CHICKEN"),
        (
            "stuffed_pumpkin",
            "Bowl of Stuffed Pumpkin",
            "STUFFED_PUMPKIN",
        ),
        (
            "honey_glazed_ham",
            "Plate of Honey Glazed Ham",
            "HONEY_GLAZED_HAM",
        ),
        ("shepherds_pie", "Plate of Shepherd's Pie", "SHEPHERDS_PIE"),
        ("gleaming_salad", "Bowl of Gleaming Salad", "GLEAMING_SALAD"),
    ] {
        crate::register_food(
            defaults,
            registry,
            id,
            name,
            profile,
            Some(("minecraft:bowl", 16)),
        )?;
    }
    Ok(())
}
