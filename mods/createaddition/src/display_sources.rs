//! Released accumulator and digital adapter Display Link sources.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::Content,
    services::{self, create_display_sources as display},
};
use std::sync::OnceLock;

const ACCUMULATOR: &str = "createaddition:modular_accumulator";
const ADAPTER: &str = "createaddition:digital_adapter";
const MAX_LINES: u32 = 16;
static DISPLAY: OnceLock<display::DisplaySources> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAY.set(display::require()?);
    let _ = CONTENT.set(content);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let display = DISPLAY.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (mode, name) in [
        "Accumulator - Progress Bar",
        "Accumulator - Percentage",
        "Accumulator - Energy Stored",
        "Accumulator - Total Capacity",
        "Accumulator - Remaining Energy",
    ]
    .into_iter()
    .enumerate()
    {
        display.register(
            reg,
            ACCUMULATOR,
            ACCUMULATOR,
            mode as i32,
            name,
            display::ALLOW_LABEL
                | match mode {
                    0 => display::PROGRESS_LAYOUT,
                    1 => display::NUMERIC_LAYOUT,
                    _ => 0,
                },
            read_accumulator,
        )?;
    }
    display.register(
        reg,
        ADAPTER,
        ADAPTER,
        0,
        "Digital Adapter",
        display::MULTI_LINE,
        read_adapter,
    )
}

// Util.format(int) uses one decimal even for whole SI prefixes.
fn energy_text(value: f32) -> String {
    let n = (f64::from(value) + 0.5).floor() as i32;
    for (threshold, suffix) in [(1_000_000_000, "G"), (1_000_000, "M"), (1000, "K")] {
        if n >= threshold {
            let tenths = (f64::from(n) / (f64::from(threshold) / 10.0) + 0.5).floor();
            return format!("{:.1}{suffix}fe", tenths / 10.0);
        }
    }
    format!("{n}fe")
}

fn accumulator_text(
    stored: i32,
    capacity: i32,
    mode: i32,
    columns: usize,
    label: &str,
    scale: (usize, usize),
) -> Option<String> {
    let stored = stored as f32;
    let capacity = capacity as f32;
    let fraction = if capacity == 0.0 {
        0.0
    } else {
        stored / capacity
    };
    Some(match mode {
        0 => {
            let label_width = if label.is_empty() {
                0
            } else {
                label.encode_utf16().count() + 1
            };
            let length = columns.saturating_sub(label_width).min(128) * scale.0 / scale.1;
            let filled = (fraction.clamp(0.0, 1.0) * length as f32) as usize;
            format!(
                "{}{}",
                "\u{2588}".repeat(filled),
                "\u{2592}".repeat(length - filled)
            )
        }
        1 => format!("{}%", (fraction * 100.0) as i32),
        2 => energy_text(if capacity == 0.0 { 0.0 } else { stored }),
        3 => energy_text(capacity),
        4 => energy_text(if capacity == 0.0 {
            0.0
        } else {
            capacity - stored
        }),
        _ => return None,
    })
}

unsafe extern "C" fn read_accumulator(context: *const display::Context, sink: abi::Sink) -> bool {
    std::panic::catch_unwind(|| {
        // SAFETY: Create supplies a live synchronous context and sink.
        let Some(ctx) = (unsafe { context.as_ref() }) else {
            return false;
        };
        // SAFETY: the world and source configuration are borrowed for this callback.
        let config: serde_json::Value =
            serde_json::from_str(unsafe { ctx.source_config.str() }).unwrap_or_default();
        let label = config
            .get("Label")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let result = unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                let (stored, capacity) = crate::accumulator::display_energy(world, ctx.source)?;
                let mut state = [moddedmc_api::content::UNLOADED_STATE];
                let scale = if world.read(&[ctx.target], &mut state) {
                    match CONTENT.get()?.describe_state(state[0])?.split('[').next()? {
                        "create:nixie_tube" => (1, 1),
                        "create:display_board" => (7, 9),
                        _ => (6, 9),
                    }
                } else {
                    return None;
                };
                accumulator_text(
                    stored,
                    capacity,
                    ctx.mode,
                    ctx.target_width as usize,
                    label,
                    scale,
                )
            })
        }
        .flatten();
        let Some(line) = result else {
            return false;
        };
        // SAFETY: Create copies the borrowed line during put.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::from(line.as_str())) };
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn read_adapter(context: *const display::Context, sink: abi::Sink) -> bool {
    // SAFETY: the synchronous provider context and sink are live for this call.
    let Some(ctx) = (unsafe { context.as_ref() }) else {
        return false;
    };
    // The exact release initializes sixteen transient empty text lines. Its
    // optional ComputerCraft peripheral is not exposed by the native host yet.
    for line in 0..ctx.max_lines.min(MAX_LINES) {
        unsafe { (sink.put)(sink.ctx, u64::from(line), abi::Str::EMPTY) };
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_modes_and_si_formatting() {
        assert_eq!(
            accumulator_text(2_000_000, 8_000_000, 1, 15, "", (6, 9)).as_deref(),
            Some("25%")
        );
        assert_eq!(energy_text(2_000_000.0), "2.0Mfe");
        assert_eq!(energy_text(999.0), "999fe");
        assert_eq!(energy_text(1250.0), "1.3Kfe");
        assert_eq!(energy_text(1_000_000_000.0), "1.0Gfe");
        assert_eq!(
            accumulator_text(2_000_000, 8_000_000, 4, 15, "", (6, 9)).as_deref(),
            Some("6.0Mfe")
        );
        assert_eq!(
            accumulator_text(1, 2, 0, 8, "A", (1, 1)).as_deref(),
            Some("\u{2588}\u{2588}\u{2588}\u{2592}\u{2592}\u{2592}")
        );
        assert_eq!(
            accumulator_text(0, 0, 1, 15, "", (6, 9)).as_deref(),
            Some("0%")
        );
    }
}
