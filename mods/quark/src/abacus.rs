//! AbacusItem server-side binding. The companion derives live presentation
//! from the item anchor and actual client pick using the measurement descriptor.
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
        )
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
    // Match the default inclusive HUD count for the server acknowledgement.
    if distance + 1 >= MAX_COUNT {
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

pub(crate) fn use_abacus(args: &mut UseOnBlock<'_>) -> UseResult {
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
    // Retain the binding/measurement acknowledgement for server-side consumers.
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
