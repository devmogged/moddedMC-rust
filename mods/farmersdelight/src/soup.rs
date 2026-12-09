use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    items::{self, VanillaItemOverrides},
};

const RABBIT_STEW: &str = "minecraft:rabbit_stew";
const SOUP_STACK_SIZE: i32 = 16;
static OVERRIDES: OnceLock<VanillaItemOverrides> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let overrides = items::require_vanilla_overrides()?;
    overrides.require_components()?;
    let _ = OVERRIDES.set(overrides);
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let overrides = OVERRIDES.get().ok_or(invalid)?;
    let config = &crate::config::get().overrides;
    if config.stack_size.enable_stackable_soup_items {
        for item in &config.stack_size.soup_item_list {
            let components = Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(SOUP_STACK_SIZE),
            )]));
            overrides.components(registry, item, &saved_patch(item, components)?)?;
        }
    }
    for base in &crate::food_values::reference().vanilla_soup_overrides {
        let item = base.item_id.as_deref().ok_or(invalid)?;
        let profile = if item == RABBIT_STEW && config.enable_rabbit_stew_buff {
            crate::food_values::profile("RABBIT_STEW_BUFF").ok_or(invalid)?
        } else if config.enable_vanilla_soup_extra_effects {
            base
        } else {
            continue;
        };
        let mut components = crate::food_components(profile, None)?;
        if config.enable_vanilla_soup_extra_effects {
            crate::food_tooltips::profile_effects(&mut components, base, false);
        }
        overrides.components(registry, item, &saved_patch(item, components)?)?;
    }
    Ok(())
}

fn saved_patch(item: &str, components: Value) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(item.to_owned())),
        ("count", Value::Int(1)),
        ("components", components),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}
