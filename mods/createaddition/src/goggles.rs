//! Released Additions machine tooltips through Create's viewer-local goggles.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    block_tooltips::{self, BlockTooltips, Context},
    content::World,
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
const DARK: u32 = 0x555555;
const GOLD: u32 = 0xffaa00;

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = TOOLTIPS.set(block_tooltips::require()?);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let tooltips = TOOLTIPS.get().ok_or(RegistrationError::InvalidDefinition)?;
    tooltips.register(registry, "createaddition:modular_accumulator", accumulator)?;
    for id in [
        crate::machines::MOTOR,
        crate::machines::ALTERNATOR,
        crate::machines::PUMP,
        crate::machines::SERVO,
    ] {
        tooltips.register(registry, id, power_machine)?;
    }
    tooltips.register(registry, crate::tesla::ID, tesla)?;
    for id in crate::wire_runtime::CONNECTOR_IDS {
        tooltips.register(registry, id, connector)?;
    }
    tooltips.register(registry, "createaddition:redstone_relay", relay)?;
    tooltips.register(registry, crate::liquid_burner::ID, burner)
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
    // SAFETY: forwarding the live synchronous provider context and sink.
    unsafe {
        read_rows(context, sink, |world, pos| {
            let (stored, capacity) = crate::accumulator::display_energy(world, pos)?;
            Some(accumulator_rows(stored, capacity))
        })
    }
}

fn text(value: &str, color: u32) -> Value {
    json!({"text": value, "color": color})
}

fn number(value: i32, color: u32) -> Value {
    json!({"number": f64::from(value), "color": color})
}

fn translated(key: &str, fallback: &str, color: u32) -> Value {
    json!({"key": key, "fallback": fallback, "color": color})
}

fn mb(color: u32) -> Value {
    translated("create.generic.unit.millibuckets", "mB", color)
}

fn row(parts: Vec<Value>) -> Value {
    json!({"indent": 1, "parts": parts})
}

fn current_speed() -> Value {
    translated(
        "create.gui.goggles.at_current_speed",
        "at current speed",
        DARK,
    )
}

fn stress_row(value: f32) -> Value {
    row(vec![
        json!({"number": f64::from(value), "color": AQUA}),
        text(" ", AQUA),
        translated("create.generic.unit.stress", "su", AQUA),
        text(" ", DARK),
        current_speed(),
    ])
}

fn power_rows(machine: crate::machines::PowerReadout) -> Value {
    use crate::machines::PowerReadout;
    let mut rows = Vec::new();
    let (production, rate) = match machine {
        PowerReadout::Motor { capacity, rate } => {
            if crate::config::get().max_stress != 0 {
                rows.push(label(
                    "create.gui.goggles.generator_stats",
                    "Generator Stats:",
                    WHITE,
                ));
                rows.push(label(
                    "create.tooltip.capacityProvided",
                    "Kinetic Stress Capacity:",
                    GRAY,
                ));
                rows.push(stress_row(capacity));
            }
            (false, rate)
        }
        PowerReadout::Alternator { impact, rate } => {
            if crate::config::get().max_stress != 0 {
                rows.push(label(
                    "create.gui.goggles.kinetic_stats",
                    "Kinetic Stats:",
                    WHITE,
                ));
                rows.push(label(
                    "create.tooltip.stressImpact",
                    "Kinetic Stress Impact:",
                    GRAY,
                ));
                rows.push(stress_row(impact));
            }
            (true, rate)
        }
        PowerReadout::Pump { rate } => (false, rate),
    };
    rows.push(if production {
        label(
            "createaddition.tooltip.energy.production",
            "Energy Generated:",
            GRAY,
        )
    } else {
        label(
            "createaddition.tooltip.energy.consumption",
            "Energy Usage:",
            GRAY,
        )
    });
    rows.push(row(vec![
        text(&format!("{}/t ", energy_text(rate)), AQUA),
        current_speed(),
    ]));
    json!({"lines": rows})
}

unsafe extern "C" fn power_machine(context: *const Context, sink: abi::Sink) -> bool {
    // SAFETY: forwarding the live synchronous provider context and sink.
    unsafe {
        read_rows(context, sink, |world, pos| {
            crate::machines::power_readout(world, pos).map(power_rows)
        })
    }
}

fn connector_rows(mode: &str, pushed: i32) -> Option<Value> {
    let fallback = match mode {
        "none" => "None",
        "pull" => "Pull",
        "push" => "Push",
        "passive" => "Passive",
        _ => return None,
    };
    Some(json!({"lines": [
        label("createaddition.tooltip.connector.info", "Connector Info:", WHITE),
        label("createaddition.tooltip.energy.mode", "Mode:", GRAY),
        row(vec![translated(&format!("createaddition.tooltip.energy.{mode}"), fallback, AQUA)]),
        label("createaddition.tooltip.energy.usage", "Network Usage:", GRAY),
        row(vec![text(&format!("{}/t", energy_text(pushed)), AQUA)]),
    ]}))
}

unsafe extern "C" fn connector(context: *const Context, sink: abi::Sink) -> bool {
    // SAFETY: forwarding the live synchronous provider context and sink.
    unsafe {
        read_rows(context, sink, |world, pos| {
            let (mode, pushed) = crate::wire_runtime::connector_readout(world, pos)?;
            connector_rows(mode, pushed)
        })
    }
}

fn relay_rows(mode: &str, pushed: i32) -> Option<Value> {
    let fallback = match mode {
        "push" => "Push",
        "pull" => "Pull",
        _ => return None,
    };
    Some(json!({"lines": [
        label("createaddition.tooltip.relay.info", "Relay Info:", WHITE),
        label("createaddition.tooltip.energy.selected", "Focused Connector:", GRAY),
        row(vec![translated(&format!("createaddition.tooltip.energy.{mode}"), fallback, AQUA)]),
        label("createaddition.tooltip.energy.usage", "Network Usage:", GRAY),
        row(vec![text(&format!("{}/t", energy_text(pushed)), AQUA)]),
    ]}))
}

unsafe extern "C" fn relay(context: *const Context, sink: abi::Sink) -> bool {
    // SAFETY: host lends the original callback pointer and sink synchronously.
    let Some(hit) = (unsafe { block_tooltips::hit_location(context) }) else {
        return false;
    };
    // SAFETY: forwarding the live synchronous provider context and sink.
    unsafe {
        read_rows(context, sink, |world, pos| {
            let (mode, pushed) = crate::wire_runtime::relay_readout(world, pos, hit.0)?;
            relay_rows(mode, pushed)
        })
    }
}

// The released Util.formatTime uses strictly greater-than boundaries and
// truncating integer division rather than rounding the remaining duration.
fn time_text(ticks: i32) -> String {
    if ticks > 1200 {
        format!("{}m", ticks / 1200)
    } else if ticks > 20 {
        format!("{}s", ticks / 20)
    } else {
        format!("{ticks}t")
    }
}

fn tesla_rows(remaining: i32) -> Value {
    let time = if remaining == -1 {
        "∞".to_owned()
    } else {
        time_text(remaining)
    };
    json!({"lines": [
        label("createaddition.tooltip.charging.info", "Tesla Coil Info:", WHITE),
        row(vec![
            translated("createaddition.tooltip.charging.time_remaining", "Charge Time Remaining:", GRAY),
            text(" ", GRAY),
            text(&time, AQUA),
        ]),
    ]})
}

unsafe extern "C" fn tesla(context: *const Context, sink: abi::Sink) -> bool {
    // SAFETY: forwarding the live synchronous provider context and sink.
    unsafe {
        read_rows(context, sink, |world, pos| {
            crate::tesla::display_remaining(world, pos).map(tesla_rows)
        })
    }
}

fn burner_rows(tank: crate::liquid_burner::DisplayTank) -> Value {
    let mut rows = vec![label(
        "create.gui.goggles.fluid_container",
        "Fluid Container Info:",
        WHITE,
    )];
    if let Some(id) = tank.fluid {
        let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", &id));
        let category = if namespace == "minecraft" {
            "block"
        } else {
            "fluid"
        };
        rows.push(row(vec![translated(
            &format!("{category}.{namespace}.{}", path.replace('/', ".")),
            &path.replace(['_', '/'], " "),
            GRAY,
        )]));
        rows.push(row(vec![
            number(tank.amount, GOLD),
            text(" ", GOLD),
            mb(GOLD),
            text(" / ", GRAY),
            number(tank.capacity, DARK),
            text(" ", DARK),
            mb(DARK),
        ]));
    } else {
        rows.push(row(vec![
            translated(
                "create.gui.goggles.fluid_container.capacity",
                "Capacity: ",
                GRAY,
            ),
            number(tank.capacity, GOLD),
            text(" ", GOLD),
            mb(GOLD),
        ]));
    }
    if tank.remaining > 20 {
        rows.push(row(vec![
            translated(
                "createaddition.tooltip.liquid_burning.time_remaining",
                "Burn Time Remaining:",
                GRAY,
            ),
            text(" ", GRAY),
            text(&time_text(tank.remaining), AQUA),
        ]));
    }
    json!({"lines": rows})
}

unsafe extern "C" fn burner(context: *const Context, sink: abi::Sink) -> bool {
    // SAFETY: forwarding the live synchronous provider context and sink.
    unsafe {
        read_rows(context, sink, |world, pos| {
            crate::liquid_burner::display_tank(world, pos).map(burner_rows)
        })
    }
}

unsafe fn read_rows(
    context: *const Context,
    sink: abi::Sink,
    read: impl for<'a> FnOnce(World<'a>, Pos) -> Option<Value>,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the host lends the context for this synchronous callback.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        if context.size < size_of::<Context>() {
            return false;
        }
        // SAFETY: the borrowed world is live for this read-only lookup.
        let Some(rows) = (unsafe {
            moddedmc_api::services::with_borrowed_world(context.world, |world| {
                read(world, context.position)
            })
        })
        .flatten() else {
            return false;
        };
        let Ok(bytes) = serde_json::to_vec(&rows) else {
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

    #[test]
    fn machine_rows_preserve_inherited_stress_and_energy_rates() {
        use crate::machines::PowerReadout;
        let motor = power_rows(PowerReadout::Motor {
            capacity: 2048.0,
            rate: 60,
        });
        assert_eq!(motor["lines"][2]["parts"][0]["number"], 2048.0);
        assert_eq!(
            motor["lines"][3]["parts"][0]["key"],
            "createaddition.tooltip.energy.consumption"
        );
        assert_eq!(motor["lines"][4]["parts"][0]["text"], "60⚡/t ");
        let alternator = power_rows(PowerReadout::Alternator {
            impact: 4096.0,
            rate: 90,
        });
        assert_eq!(alternator["lines"][2]["parts"][0]["number"], 4096.0);
        assert_eq!(
            alternator["lines"][3]["parts"][0]["key"],
            "createaddition.tooltip.energy.production"
        );
        assert_eq!(alternator["lines"][4]["parts"][0]["text"], "90⚡/t ");
        let pump = power_rows(PowerReadout::Pump { rate: 0 });
        assert_eq!(pump["lines"].as_array().unwrap().len(), 2);
        assert_eq!(pump["lines"][1]["parts"][0]["text"], "0⚡/t ");
    }

    #[test]
    fn burner_time_boundaries_and_empty_tank() {
        for (ticks, expected) in [
            (20, "20t"),
            (21, "1s"),
            (1200, "60s"),
            (1201, "1m"),
            (2399, "1m"),
        ] {
            assert_eq!(time_text(ticks), expected);
        }
        let rows = burner_rows(crate::liquid_burner::DisplayTank {
            fluid: None,
            amount: 0,
            capacity: 2500,
            remaining: 20,
        });
        assert_eq!(rows["lines"].as_array().unwrap().len(), 2);
        assert_eq!(rows["lines"][1]["parts"][1]["number"], 2500.0);
    }

    #[test]
    fn burner_filled_tank_and_live_time() {
        let rows = burner_rows(crate::liquid_burner::DisplayTank {
            fluid: Some("createaddition:seed_oil".into()),
            amount: 750,
            capacity: 1000,
            remaining: 2000,
        });
        assert_eq!(
            rows["lines"][1]["parts"][0]["key"],
            "fluid.createaddition.seed_oil"
        );
        assert_eq!(rows["lines"][2]["parts"][0]["number"], 750.0);
        assert_eq!(rows["lines"][3]["parts"][2]["text"], "1m");
        assert_eq!(rows["lines"][3]["parts"][2]["color"], AQUA);
    }
}
