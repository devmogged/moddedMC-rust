//! Released Additions machine tooltips through Create's viewer-local goggles.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    block_tooltips::{self, BlockTooltips, Context},
};
use serde_json::{Value, json};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

static TOOLTIPS: OnceLock<BlockTooltips> = OnceLock::new();
const WHITE: u32 = 0xffffff;
const GRAY: u32 = 0xaaaaaa;
const AQUA: u32 = 0x55ffff;

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = TOOLTIPS.set(block_tooltips::require()?);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    TOOLTIPS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(registry, "createaddition:modular_accumulator", accumulator)
}

fn label(key: &str, fallback: &str, color: u32) -> Value {
    json!({"parts": [{"key": key, "fallback": fallback, "color": color}]})
}

// Util.format(int) in the exact 1.7.2 release: one decimal for K/M/G,
// rounding before formatting, with no suffix for values below 1000.
fn energy_text(value: i32) -> String {
    let (divisor, suffix) = match value {
        1_000_000_000.. => (100_000_000, "G"),
        1_000_000.. => (100_000, "M"),
        1_000.. => (100, "K"),
        _ => return format!("{value}⚡"),
    };
    let tenths = (i64::from(value) + divisor / 2) / divisor;
    format!("{}.{}{suffix}⚡", tenths / 10, tenths % 10)
}

fn energy_row(value: i32) -> Value {
    json!({"indent": 1, "parts": [{"text": energy_text(value), "color": AQUA}]})
}

fn accumulator_rows(stored: i32, capacity: i32) -> Value {
    json!({"lines": [
        label("createaddition.tooltip.accumulator.info", "Accumulator Info:", WHITE),
        label("createaddition.tooltip.energy.stored", "Stored Energy:", GRAY),
        energy_row(stored),
        label("createaddition.tooltip.energy.capacity", "Capacity:", GRAY),
        energy_row(capacity),
    ]})
}

unsafe extern "C" fn accumulator(context: *const Context, sink: abi::Sink) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the host lends the context for this synchronous callback.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        if context.size < size_of::<Context>() {
            return false;
        }
        // SAFETY: the borrowed world is live for this read-only controller lookup.
        let Some((stored, capacity)) = (unsafe {
            moddedmc_api::services::with_borrowed_world(context.world, |world| {
                crate::accumulator::display_energy(world, context.position)
            })
        })
        .flatten() else {
            return false;
        };
        let Ok(bytes) = serde_json::to_vec(&accumulator_rows(stored, capacity)) else {
            return false;
        };
        // SAFETY: the host's sink copies the bytes before returning.
        unsafe { block_tooltips::emit(sink, &bytes) }
    }))
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_energy_formatting_keeps_suffix_and_rounding_boundaries() {
        for (value, expected) in [
            (0, "0⚡"),
            (999, "999⚡"),
            (1000, "1.0K⚡"),
            (1050, "1.1K⚡"),
            (999_999, "1000.0K⚡"),
            (7_500_000, "7.5M⚡"),
            (2_000_000_000, "2.0G⚡"),
        ] {
            assert_eq!(energy_text(value), expected);
        }
    }

    #[test]
    fn accumulator_rows_preserve_release_order_and_colors() {
        let rows = accumulator_rows(7_500_000, 8_000_000);
        assert_eq!(
            rows["lines"][0]["parts"][0]["key"],
            "createaddition.tooltip.accumulator.info"
        );
        assert_eq!(rows["lines"][2]["parts"][0]["text"], "7.5M⚡");
        assert_eq!(rows["lines"][2]["parts"][0]["color"], AQUA);
        assert_eq!(rows["lines"][4]["parts"][0]["text"], "8.0M⚡");
    }
}
