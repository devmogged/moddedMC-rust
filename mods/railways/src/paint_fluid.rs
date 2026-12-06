use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry, abi,
    services::{self, item_fluid},
};

const PAINT: &str = "railways:paint";
const WATER: &str = "minecraft:water";
const EMPTY: &str = "railways:empty_paint_pitcher";
const LEVEL_MB: u32 = 125;
const MAX_LEVELS: u32 = super::release_items::MAX_LEVELS as u32;
type Tag = HashMap<String, Value>;

static TABLE: item_fluid::Table = item_fluid::Table {
    size: size_of::<item_fluid::Table>(),
    inspect,
    plan,
};

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: TABLE has the stable v1 ABI and lives for the whole process.
    unsafe {
        services.publish(
            registry,
            "railways:item_fluid",
            item_fluid::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn inspect(
    stack: abi::Str,
    ctx: *mut std::ffi::c_void,
    visit: item_fluid::Visit,
) -> bool {
    std::panic::catch_unwind(|| {
        // SAFETY: the stack bytes are borrowed for the duration of inspection.
        let Ok(stack) = fastnbt::from_bytes::<Tag>(unsafe { stack.bytes() }) else {
            return false;
        };
        let Some(Value::String(id)) = stack.get("id") else {
            return false;
        };
        let capacity = MAX_LEVELS * LEVEL_MB;
        if id == EMPTY {
            // SAFETY: the visitor and context are lent for this inspection.
            unsafe { visit(ctx, abi::Str::new(&[]), abi::Str::new(&[]), 0, capacity) };
            return true;
        }
        let Some(color) = color_of_item(id) else {
            return false;
        };
        let level = match stack.get("components") {
            Some(Value::Compound(components)) => match components.get("minecraft:custom_data") {
                Some(Value::Compound(custom)) => match custom.get("FillLevel") {
                    Some(Value::Int(level)) => u32::try_from(*level).ok(),
                    _ => Some(MAX_LEVELS),
                },
                _ => Some(MAX_LEVELS),
            },
            _ => Some(MAX_LEVELS),
        };
        let Some(level) = level.filter(|level| (1..=MAX_LEVELS).contains(level)) else {
            return false;
        };
        let Some((id, components)) = fluid_for(color) else {
            return false;
        };
        // SAFETY: the visitor borrows the components for this call.
        unsafe {
            visit(
                ctx,
                id.into(),
                abi::Str::new(&components),
                level * LEVEL_MB,
                capacity,
            )
        };
        true
    })
    .unwrap_or(false)
}

fn fluid_for(color: &str) -> Option<(&'static str, Vec<u8>)> {
    if color == "sandy" {
        Some((WATER, Vec::new()))
    } else {
        Some((
            PAINT,
            fastnbt::to_bytes(&fastnbt::nbt!({"Color": color})).ok()?,
        ))
    }
}

fn color_of_item(id: &str) -> Option<&str> {
    let color = id
        .strip_prefix("railways:")?
        .strip_suffix("_paint_pitcher")?;
    (color == "sandy" || dye_color(color)).then_some(color)
}

fn dye_color(color: &str) -> bool {
    color != "netherite"
        && super::palettes::COLORS
            .iter()
            .any(|&(key, _, _)| key == color)
}

unsafe extern "C" fn plan(
    item: abi::Str,
    fluid: abi::Str,
    components: abi::Str,
    limit: u32,
    insert: bool,
    out: abi::Sink,
) -> u32 {
    std::panic::catch_unwind(|| {
        // SAFETY: the stack, id, and component bytes are borrowed for this call.
        let requested = unsafe { (fluid.str(), components.bytes()) };
        let Some((item, id, data, amount)) = plan_transfer(
            unsafe { item.bytes() },
            if insert { requested.0 } else { "" },
            requested.1,
            limit,
        ) else {
            return 0;
        };
        if requested != (id, data.as_slice()) {
            return 0;
        }
        // SAFETY: the synchronous sink copies the result before returning.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&item)) };
        amount
    })
    .unwrap_or_default()
}

fn plan_transfer(
    item: &[u8],
    fluid: &str,
    components: &[u8],
    limit: u32,
) -> Option<(Vec<u8>, &'static str, Vec<u8>, u32)> {
    let mut stack: Tag = fastnbt::from_bytes(item).ok()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    let current = color_of_item(id).map(str::to_owned);
    if id != EMPTY && current.is_none() {
        return None;
    }
    let filled = current.is_some();
    let tags = stack
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(Tag::new()));
    let Value::Compound(tags) = tags else {
        return None;
    };
    let custom = tags
        .entry("minecraft:custom_data".to_owned())
        .or_insert_with(|| Value::Compound(Tag::new()));
    let Value::Compound(custom) = custom else {
        return None;
    };
    let existing = if filled {
        match custom.get("FillLevel") {
            Some(Value::Int(value)) => u32::try_from(*value).ok()?.min(MAX_LEVELS),
            _ => MAX_LEVELS,
        }
    } else {
        0
    };
    let (color, next, moved) = if fluid.is_empty() {
        let moved = existing.min(limit / LEVEL_MB);
        (current?, existing - moved, moved)
    } else {
        let color = match fluid {
            WATER => "sandy".to_owned(),
            PAINT => {
                let mut data: Tag = fastnbt::from_bytes(components).ok()?;
                let Value::String(color) = data.remove("Color")? else {
                    return None;
                };
                if !dye_color(&color) {
                    return None;
                }
                color
            }
            _ => return None,
        };
        if current.is_some_and(|current| current != color) {
            return None;
        }
        let moved = (MAX_LEVELS - existing).min(limit / LEVEL_MB);
        (color, existing + moved, moved)
    };
    if moved == 0 {
        return None;
    }
    let (id, data) = fluid_for(&color)?;
    if next == 0 {
        custom.remove("FillLevel");
        tags.remove("minecraft:max_stack_size");
        tags.remove("minecraft:consumable");
        stack.insert("id".to_owned(), Value::String(EMPTY.to_owned()));
    } else {
        custom.insert(
            "FillLevel".to_owned(),
            Value::Int(i32::try_from(next).ok()?),
        );
        stack.insert(
            "id".to_owned(),
            Value::String(format!("railways:{color}_paint_pitcher")),
        );
    }
    stack.insert("count".to_owned(), Value::Int(1));
    Some((fastnbt::to_bytes(&stack).ok()?, id, data, moved * LEVEL_MB))
}
