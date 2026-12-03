//! AbacusItem server-side binding and a stock-client two-click measurement.
//! The Java client's continuously updated HUD and outline are not server APIs.
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    interaction::{self, InteractionExtension, UseOnBlock, UseResult},
    items::{self, Item},
};

const ID: &str = "quark:abacus";
const BOUNDS: &str = "quark:bounds_pos";
const UNSET: [i32; 3] = [0, -999, 0];
const MAX_COUNT: i64 = 48;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
    items::require_defaults()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {"minecraft:max_stack_size": 1i32}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: ID,
                display_name: "Abacus",
                carrier: "minecraft:paper",
                model: "quark:item/abacus_unset",
            },
            &defaults,
        )?;
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_use_on_block(reg, use_abacus)
}

fn coordinates(pos: Pos) -> [i32; 3] {
    [pos.x, pos.y, pos.z]
}

fn distance_label(from: [i32; 3], to: [i32; 3]) -> String {
    let distance: i64 = from
        .into_iter()
        .zip(to)
        .map(|(a, b)| (i64::from(a) - i64::from(b)).abs())
        .sum();
    // Source HUD counts both endpoints, and clamps Manhattan distance at 48.
    if distance >= MAX_COUNT {
        format!("{MAX_COUNT}+")
    } else {
        (distance + 1).to_string()
    }
}

fn toggle(bytes: &[u8], target: [i32; 3]) -> Option<(Vec<u8>, Option<[i32; 3]>)> {
    let Value::Compound(mut stack) = fastnbt::from_bytes::<Value>(bytes).ok()? else {
        return None;
    };
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == ID)
        || !matches!(stack.get("count"), Some(Value::Int(1)))
    {
        return None;
    }
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Default::default()))
    else {
        return None;
    };
    // Custom-data projection preserves the release's coordinate component without
    // sending an unknown data-component type to the stock client.
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Default::default()))
    else {
        return None;
    };
    let previous = match custom.get(BOUNDS) {
        None => None,
        Some(Value::IntArray(value)) => {
            let pos: [i32; 3] = value.as_ref().try_into().ok()?;
            (pos[1] != UNSET[1]).then_some(pos)
        }
        _ => return None,
    };
    let next = if previous.is_some() { UNSET } else { target };
    custom.insert(BOUNDS.into(), Value::IntArray(IntArray::new(next.to_vec())));
    Some((fastnbt::to_bytes(&Value::Compound(stack)).ok()?, previous))
}

fn use_abacus(args: &mut UseOnBlock<'_>) -> UseResult {
    if args.item != ID {
        return UseResult::Pass;
    }
    let target = coordinates(args.position);
    let Some((after, previous)) = args.stack.read().and_then(|bytes| toggle(&bytes, target)) else {
        return UseResult::Fail;
    };
    if !args.stack.write(&after) {
        return UseResult::Fail;
    }
    // Stock-client presentation: measure the second clicked block before clearing
    // the anchor, rather than claiming the original continuously rendered HUD.
    let message = previous.map_or_else(
        || {
            format!(
                "Abacus: bound to {}, {}, {}",
                target[0], target[1], target[2]
            )
        },
        |from| format!("Abacus: {} blocks", distance_label(from, target)),
    );
    args.action_bar(&message);
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_roundtrip_preserves_unrelated_components() {
        let bytes = fastnbt::to_bytes(&fastnbt::nbt!({"id": ID, "count": 1i32, "components": {"minecraft:custom_data": {"other": 7i32}}})).unwrap();
        let (bound, previous) = toggle(&bytes, [-1, 64, 3]).unwrap();
        assert_eq!(previous, None);
        let (cleared, previous) = toggle(&bound, [2, 64, 3]).unwrap();
        assert_eq!(previous, Some([-1, 64, 3]));
        let value: Value = fastnbt::from_bytes(&cleared).unwrap();
        assert_eq!(
            value,
            fastnbt::nbt!({"id": ID, "count": 1i32, "components": {"minecraft:custom_data": {"other": 7i32, "quark:bounds_pos": Value::IntArray(IntArray::new(UNSET.to_vec()))}}})
        );
        assert_eq!(toggle(&cleared, [0, 70, 0]).unwrap().1, None);
    }

    #[test]
    fn count_is_inclusive_manhattan_and_caps_at_released_limit() {
        assert_eq!(distance_label([0; 3], [0; 3]), "1");
        assert_eq!(distance_label([0; 3], [-2, 3, 4]), "10");
        assert_eq!(distance_label([0; 3], [47, 0, 0]), "48");
        assert_eq!(distance_label([0; 3], [48, 0, 0]), "48+");
        assert_eq!(distance_label([i32::MIN; 3], [i32::MAX; 3]), "48+");
    }

    #[test]
    fn malformed_or_stacked_items_do_not_mutate() {
        for value in [
            fastnbt::nbt!({"id": ID, "count": 2i32}),
            fastnbt::nbt!({"id": "minecraft:paper", "count": 1i32}),
            fastnbt::nbt!({"id": ID, "count": 1i32, "components": {"minecraft:custom_data": {"quark:bounds_pos": 7i32}}}),
        ] {
            assert!(toggle(&fastnbt::to_bytes(&value).unwrap(), [1, 2, 3]).is_none());
        }
    }
}
