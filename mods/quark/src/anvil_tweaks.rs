use std::{borrow::Cow, fs, io::ErrorKind};

use moddedmc_api::{InterfaceUnavailable, RegistrationError, Registry, anvil};
use serde_json::Value;

const DIAMOND_REPAIRS: [&str; 9] = [
    "minecraft:netherite_sword=minecraft:diamond",
    "minecraft:netherite_pickaxe=minecraft:diamond",
    "minecraft:netherite_axe=minecraft:diamond",
    "minecraft:netherite_shovel=minecraft:diamond",
    "minecraft:netherite_hoe=minecraft:diamond",
    "minecraft:netherite_helmet=minecraft:diamond",
    "minecraft:netherite_chestplate=minecraft:diamond",
    "minecraft:netherite_leggings=minecraft:diamond",
    "minecraft:netherite_boots=minecraft:diamond",
];

fn config(file: &str) -> Value {
    match fs::read_to_string(moddedmc_api::data_dir().join(file)) {
        Ok(text) => {
            if let Ok(value) = serde_json::from_str::<Value>(&text)
                && value.is_object()
            {
                return value;
            }
            moddedmc_api::error(&format!("quark: invalid {file}; using release defaults"));
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read {file}: {err}; using release defaults"
            ));
        }
    }
    Value::Null
}

fn item_id(id: &str) -> Cow<'_, str> {
    let id = id.trim();
    if id.contains(':') {
        Cow::Borrowed(id)
    } else {
        Cow::Owned(format!("minecraft:{id}"))
    }
}

// Java String.split uses a zero limit here, dropping trailing empty tokens
// before the release checks for exactly two fields.
fn repair_change(row: &str) -> Option<(&str, &str)> {
    let (item, materials) = row.trim_end_matches('=').split_once('=')?;
    (!materials.contains('=')).then_some((item, materials))
}

fn add_material(
    rules: &anvil::AnvilRules,
    reg: &mut Registry<'_>,
    item: &str,
    material: Option<&str>,
) -> Result<(), RegistrationError> {
    let material = material.map(item_id);
    match rules.repair_material(reg, &item_id(item), material.as_deref()) {
        Ok(()) | Err(RegistrationError::InvalidDefinition) => Ok(()),
        Err(err) => Err(err),
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    anvil::require().map(|_| ())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let rules = anvil::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let repair = config("diamond-repair.json");
    if repair
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        let changes = repair
            .get("repairItemChanges")
            .and_then(Value::as_array)
            .map(|changes| changes.iter().filter_map(Value::as_str).collect())
            .unwrap_or_else(|| DIAMOND_REPAIRS.to_vec());
        for change in changes {
            if let Some((item, materials)) = repair_change(change) {
                for material in materials.split(',') {
                    add_material(&rules, reg, item, Some(material))?;
                }
            }
        }
        if let Some(items) = repair.get("unrepairableItems").and_then(Value::as_array) {
            for item in items.iter().filter_map(Value::as_str) {
                add_material(&rules, reg, item, None)?;
            }
        }
    }

    let wear = config("no-durability-on-cosmetics.json");
    if wear.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
        rules.prevent_wear(reg, None)?;
        if wear
            .get("allowCosmeticItems")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            rules.prevent_wear(reg, Some("quark:cosmetic_anvil_items"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::repair_change;

    #[test]
    fn repair_change_preserves_single_and_multiple_materials() {
        assert_eq!(repair_change("sword=diamond"), Some(("sword", "diamond")));
        assert_eq!(
            repair_change("minecraft:sword=minecraft:diamond,emerald"),
            Some(("minecraft:sword", "minecraft:diamond,emerald"))
        );
    }

    #[test]
    fn malformed_interior_separators_reject_the_whole_row() {
        for row in [
            "sword=diamond,emerald=invalid",
            "sword==diamond",
            "sword=diamond==emerald,iron",
            "sword",
            "sword=",
            "sword===",
            "",
        ] {
            assert_eq!(repair_change(row), None, "{row}");
        }
    }

    #[test]
    fn trailing_separator_empty_fields_are_discarded_like_java() {
        assert_eq!(
            repair_change("sword=diamond,emerald=="),
            Some(("sword", "diamond,emerald"))
        );
        assert_eq!(repair_change("sword=diamond="), Some(("sword", "diamond")));
    }
}
