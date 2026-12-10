//! Native item FE storage for the 1.7.2 CapacitorItem. Charging is per
//! stack's custom data, not multiplied by its count. The host-side item
//! component override represents the source's dynamic getMaxStackSize.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    services::{
        self,
        item_energy::{self, Energy, Table},
    },
};
use std::collections::HashMap;
use std::sync::OnceLock;
pub const ID: &str = "createaddition:capacitor";
type Tag = HashMap<String, Value>;
const SERVICE: &str = "createaddition:item_energy";
static HOST: OnceLock<services::Services> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    inspect,
    transfer: propose,
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    Ok(())
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime v1 service table.
    unsafe {
        host.publish(
            reg,
            SERVICE,
            item_energy::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

fn valid_stack(bytes: &[u8]) -> Option<Tag> {
    if bytes.is_empty() || bytes.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    let stack = fastnbt::from_bytes::<Tag>(bytes).ok()?;
    if !matches!(stack.get("count"), Some(Value::Int(n)) if (1..=16).contains(n)) {
        return None;
    }
    let stored = energy(&stack)?;
    (0..=crate::config::get().capacitor_capacity)
        .contains(&stored)
        .then_some(stack)
}

unsafe extern "C" fn inspect(raw: abi::Str, out: *mut Energy) -> bool {
    if raw.len > abi::MAX_STACK_BYTES || out.is_null() {
        return false;
    }
    std::panic::catch_unwind(|| {
        let Some(stack) = valid_stack(unsafe { raw.bytes() }) else {
            return false;
        };
        unsafe {
            out.write(Energy {
                stored: energy(&stack).unwrap_or_default(),
                capacity: crate::config::get().capacitor_capacity,
                can_receive: true,
                can_extract: true,
            })
        };
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn propose(
    raw: abi::Str,
    amount: i32,
    receive: bool,
    simulate: bool,
    sink: abi::Sink,
) -> i32 {
    if raw.len > abi::MAX_STACK_BYTES || amount <= 0 {
        return 0;
    }
    std::panic::catch_unwind(|| {
        let Some(mut stack) = valid_stack(unsafe { raw.bytes() }) else {
            return 0;
        };
        let accepted = transfer(&mut stack, amount, receive, simulate);
        if accepted > 0 && !simulate {
            let Ok(replacement) = fastnbt::to_bytes(&stack) else {
                return 0;
            };
            if replacement.len() > abi::MAX_STACK_BYTES {
                return 0;
            }
            unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&replacement)) };
        }
        accepted
    })
    .unwrap_or(0)
}
pub fn energy(stack: &Tag) -> Option<i32> {
    if !matches!(stack.get("id"),Some(Value::String(id)) if id==ID) {
        return None;
    }
    match stack.get("components") {
        None => Some(0),
        Some(Value::Compound(components)) => match components.get("minecraft:custom_data") {
            None => Some(0),
            Some(Value::Compound(data)) => match data.get("energy") {
                None => Some(0),
                Some(Value::Int(n)) => Some(*n),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}
pub fn set_energy(stack: &mut Tag, requested: i32) -> Option<()> {
    energy(stack)?;
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    if requested <= 0 {
        if let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data") {
            data.remove("energy");
            if data.is_empty() {
                components.remove("minecraft:custom_data");
            }
        }
        components.remove("minecraft:max_stack_size");
        if components.is_empty() {
            stack.remove("components");
        }
    } else {
        let Value::Compound(data) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Tag::new()))
        else {
            return None;
        };
        data.insert(
            "energy".into(),
            Value::Int(requested.min(crate::config::get().capacitor_capacity)),
        );
        components.insert("minecraft:max_stack_size".into(), Value::Int(1));
    }
    Some(())
}
pub fn transfer(stack: &mut Tag, requested: i32, receive: bool, simulate: bool) -> i32 {
    let Some(stored) = energy(stack) else {
        return 0;
    };
    let available = if receive {
        crate::config::get().capacitor_capacity.wrapping_sub(stored)
    } else {
        stored
    };
    let amount = requested
        .min(crate::config::get().capacitor_rate)
        .min(available)
        .max(0);
    if !simulate
        && amount > 0
        && set_energy(
            stack,
            if receive {
                stored + amount
            } else {
                stored - amount
            },
        )
        .is_none()
    {
        return 0;
    }
    amount
}
