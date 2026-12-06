//! Package item identities, inventory payloads and address matching from Create 6.0.10.

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    entities::ENTITY_SNEAKING,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult, UseOnBlock, UseResult},
    items::{self, Item, ItemDefaults},
};
use std::sync::OnceLock;

use crate::{
    ITEMS, STACKS,
    belt_inventory::{count, next_int},
    filtering::{compound, same_item, settings, settings_mut},
    processing_recipes::item_id,
};

pub(crate) const FILTER: &str = "create:package_filter";
const DATA: &str = "create:package";
const ADDRESS: &str = "package_address";
const CONTENTS: &str = "package_contents";
pub(crate) const SLOTS: usize = 9;
const STYLES: [&str; 14] = [
    "cardboard_package_12x12",
    "cardboard_package_10x12",
    "cardboard_package_10x8",
    "cardboard_package_12x10",
    "rare_creeper_package",
    "rare_darcy_package",
    "rare_evan_package",
    "rare_jinx_package",
    "rare_kryppers_package",
    "rare_simi_package",
    "rare_starlotte_package",
    "rare_thunder_package",
    "rare_up_package",
    "rare_vector_package",
];
static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DEFAULTS.set(items::require_defaults()?);
    Ok(())
}

pub(crate) fn is_package(id: &str) -> bool {
    id.strip_prefix("create:")
        .is_some_and(|path| STYLES.contains(&path))
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "components": {"minecraft:max_stack_size": 1i32}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults_api = DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for path in STYLES {
        defaults_api.add_item(
            registry,
            &Item {
                id: &format!("create:{path}"),
                display_name: if path.starts_with("rare_") {
                    "Rare Package"
                } else {
                    "Cardboard Package"
                },
                carrier: "minecraft:paper",
                model: &format!("create:item/{path}"),
            },
            &defaults,
        )?;
        crate::INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .item_use_animation(
                registry,
                &format!("create:{path}"),
                crate::logistics_package_entity::CHARGE_TICKS,
            )?;
    }
    defaults_api.add_item(
        registry,
        &Item {
            id: "create:shopping_list",
            display_name: "Shopping List",
            carrier: "minecraft:paper",
            model: "create:item/shopping_list",
        },
        &defaults,
    )?;
    ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: FILTER,
                display_name: "Package Filter",
                carrier: "minecraft:paper",
                model: "create:item/package_filter",
            },
        )
}

pub(crate) fn address(item: &Value) -> &str {
    match settings(item, DATA).and_then(|data| data.get(ADDRESS)) {
        Some(Value::String(address)) => address,
        _ => "",
    }
}

// The host only accepts vanilla data components. Keep Create's payload in
// minecraft:custom_data, without discarding the contained stacks' own components.
pub(crate) fn contents(item: &Value) -> Option<Vec<&Value>> {
    let Some(data) = settings(item, DATA) else {
        return Some(Vec::new());
    };
    let Some(entries) = data.get(CONTENTS) else {
        return Some(Vec::new());
    };
    let Value::List(entries) = entries else {
        return None;
    };
    if entries.len() > SLOTS {
        return None;
    }
    let mut occupied = [false; SLOTS];
    let mut result = Vec::with_capacity(entries.len());
    for entry in entries {
        let fields = compound(entry)?;
        let Value::Int(slot) = fields.get("slot")? else {
            return None;
        };
        let slot = usize::try_from(*slot).ok()?;
        let used = occupied.get_mut(slot)?;
        if *used {
            return None;
        }
        *used = true;
        let stack = fields.get("item")?;
        if item_id(stack).is_none() || count(stack) <= 0 {
            return None;
        }
        result.push((slot, stack));
    }
    result.sort_unstable_by_key(|(slot, _)| *slot);
    Some(result.into_iter().map(|(_, stack)| stack).collect())
}

pub(crate) fn set_address(item: &mut Value, address: &str) -> Option<()> {
    let data = settings_mut(item, DATA)?;
    if address.trim().is_empty() {
        data.remove(ADDRESS);
    } else {
        data.insert(ADDRESS.into(), Value::String(address.into()));
    }
    Some(())
}

pub(crate) fn make_package(items: &[Value], address: &str) -> Option<Value> {
    if items.is_empty() || items.len() > SLOTS {
        return None;
    }
    let style = if next_int(7500) == 0 {
        4 + next_int(10) as usize
    } else {
        next_int(4) as usize
    };
    let mut result = fastnbt::nbt!({"id": format!("create:{}", STYLES[style]), "count": 1i32});
    replace_contents(&mut result, items)?;
    set_address(&mut result, address)?;
    Some(result)
}

pub(crate) fn replace_contents(result: &mut Value, items: &[Value]) -> Option<()> {
    if items.len() > SLOTS {
        return None;
    }
    replace_slots(result, items.iter().enumerate())
}

pub(crate) fn replace_slots<'a>(
    result: &mut Value,
    items: impl Iterator<Item = (usize, &'a Value)>,
) -> Option<()> {
    let mut occupied = [false; SLOTS];
    let entries = items
        .map(|(slot, item)| {
            let taken = occupied.get_mut(slot)?;
            if *taken {
                return None;
            }
            *taken = true;
            if item_id(item).is_none() || count(item) <= 0 {
                return None;
            }
            Some(Value::Compound(std::collections::HashMap::from([
                ("slot".into(), Value::Int(slot as i32)),
                ("item".into(), item.clone()),
            ])))
        })
        .collect::<Option<Vec<_>>>()?;
    settings_mut(result, DATA)?.insert(CONTENTS.into(), Value::List(entries));
    Some(())
}

pub(crate) fn is_fragmented(item: &Value) -> bool {
    settings(item, DATA).is_some_and(|data| data.contains_key("package_order_data"))
}

pub(crate) fn order(item: &Value) -> Option<crate::logistics_order::Order> {
    let value = settings(item, DATA)?.get("package_order_data")?;
    fastnbt::from_bytes(&fastnbt::to_bytes(value).ok()?).ok()
}

pub(crate) fn set_order(item: &mut Value, order: &crate::logistics_order::Order) -> Option<()> {
    let value = fastnbt::from_bytes(&fastnbt::to_bytes(order).ok()?).ok()?;
    settings_mut(item, DATA)?.insert("package_order_data".into(), value);
    Some(())
}

pub(crate) fn match_address(package: &str, filter: &str) -> bool {
    if filter.trim().is_empty() {
        return package.trim().is_empty();
    }
    package == "*"
        || filter == "*"
        || package == filter
        || crate::logistics_address::wildcard(package, filter)
        || crate::logistics_address::wildcard(filter, package)
}

pub(crate) fn matches_filter(sample: &Value, stack: &Value, exact: bool) -> bool {
    let configured = crate::logistics_config::filter_address(sample);
    let filter = configured.as_deref().unwrap_or_else(|| address(sample));
    if filter.trim().is_empty() && same_item(sample, stack, exact) {
        return true;
    }
    item_id(stack).is_some_and(is_package) && match_address(address(stack), filter)
}

pub(crate) fn item_use(context: &mut ItemUse<'_>) -> ItemUseResult {
    if context.phase != ItemUsePhase::Start
        || !context
            .player
            .is_some_and(|player| player.flags() & ENTITY_SNEAKING != 0)
    {
        return crate::logistics_package_entity::charge_use(context);
    }
    let Some(payload) = context.stack.read().and_then(|bytes| open_payload(&bytes)) else {
        return ItemUseResult::Pass;
    };
    context.stack.shrink(1);
    for stack in payload {
        // The host's give callback inserts or drops the stack for a live player.
        let _ = context.give(&stack);
    }
    ItemUseResult::Handled
}

pub(super) fn open_payload(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let item: Value = fastnbt::from_bytes(bytes).ok()?;
    let stacks = STACKS.get()?;
    // Reject the entire box before consuming it if any payload cannot be read
    // by the host. Spawn eggs need the entity-spawn path before they can open.
    contents(&item)?
        .into_iter()
        .map(|stack| {
            if item_id(stack)?.ends_with("_spawn_egg") {
                return None;
            }
            let bytes = fastnbt::to_bytes(stack).ok()?;
            let info = stacks.info(&bytes)?;
            (info.count > 0 && info.count <= info.max_count).then_some(bytes)
        })
        .collect()
}

pub(super) fn open_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    let Some(payload) = context.stack.read().and_then(|bytes| open_payload(&bytes)) else {
        return UseResult::Fail;
    };
    context.stack.shrink(1);
    for stack in payload {
        let _ = context.give(&stack);
    }
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filtering::settings_mut;

    #[test]
    fn all_release_styles_and_no_impostors() {
        assert_eq!(STYLES.len(), 14);
        for path in STYLES {
            assert!(is_package(&format!("create:{path}")));
        }
        assert!(!is_package("create:package_filter"));
        assert!(!is_package("other:cardboard_package_12x12"));
    }

    #[test]
    fn address_matching_is_symmetric_except_for_blank_filter() {
        assert!(match_address("Factory-12", "Factory-*"));
        assert!(match_address("Factory-*", "Factory-12"));
        assert!(match_address("Dock2", "Dock?"));
        assert!(!match_address("Dock22", "Dock?"));
        assert!(!match_address("*", ""));
        assert!(match_address(" ", ""));
        assert!(match_address(r"A\*B", "A*B"));
        assert!(!match_address("north", "North"));
    }

    #[test]
    fn payload_preserves_components_and_rejects_duplicate_slots() {
        let mut box_item = fastnbt::nbt!({"id": "create:cardboard_package_12x12", "count": 1i32});
        let item = fastnbt::nbt!({"id": "minecraft:diamond", "count": 17i32,
            "components": {"minecraft:custom_data": {"marker": "retained"}}});
        let entry = Value::Compound(std::collections::HashMap::from([
            ("slot".into(), Value::Int(8)),
            ("item".into(), item.clone()),
        ]));
        settings_mut(&mut box_item, DATA)
            .unwrap()
            .insert(CONTENTS.into(), Value::List(vec![entry.clone()]));
        assert_eq!(contents(&box_item), Some(vec![&item]));
        settings_mut(&mut box_item, DATA)
            .unwrap()
            .insert(CONTENTS.into(), Value::List(vec![entry.clone(), entry]));
        assert!(contents(&box_item).is_none());
    }

    #[test]
    fn package_filter_never_matches_non_packages_with_address() {
        let mut filter = fastnbt::nbt!({"id": "create:package_filter"});
        settings_mut(&mut filter, DATA)
            .unwrap()
            .insert(ADDRESS.into(), Value::String("A*".into()));
        let mut stack = fastnbt::nbt!({"id": "create:rare_simi_package"});
        settings_mut(&mut stack, DATA)
            .unwrap()
            .insert(ADDRESS.into(), Value::String("A2".into()));
        assert!(matches_filter(&filter, &stack, false));
        assert!(!matches_filter(
            &filter,
            &fastnbt::nbt!({"id": "minecraft:stone"}),
            false
        ));
    }
}
