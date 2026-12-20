//! New Age 1.2.0 machine information, presented through Create's viewer lease.
use fastnbt::Value as Nbt;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    block_tooltips::{self, BlockTooltips, Context},
    content::{self, Content, World},
    services::{
        self,
        create_kinetics::{self, Kinetics},
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

static TOOLTIP: OnceLock<BlockTooltips> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
type Tag = HashMap<String, Nbt>;
static STRESS_ENABLED: OnceLock<bool> = OnceLock::new();
const WHITE: u32 = 0xffffff;
const GRAY: u32 = 0xaaaaaa;
const DARK: u32 = 0x555555;
const AQUA: u32 = 0x55ffff;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    // An older Create provider always enforced stress.
    let _ = STRESS_ENABLED
        .set(moddedmc_api::services::create_kinetics::stress_enabled().unwrap_or(true));
    let _ = TOOLTIP.set(block_tooltips::require()?);
    let _ = CONTENT.set(content::require()?);
    let _ = KINETICS.set(create_kinetics::require()?);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let api = TOOLTIP.get().ok_or(RegistrationError::InvalidDefinition)?;
    for id in [
        "electrical_connector",
        "carbon_brushes",
        "generator_coil",
        "street_light",
        "basic_energiser",
        "advanced_energiser",
        "reinforced_energiser",
        "basic_motor",
        "advanced_motor",
        "reinforced_motor",
        "heater",
        "heat_pipe",
        "basic_solar_heating_plate",
        "advanced_solar_heating_plate",
        "heat_pump",
        "stirling_engine",
        "reactor_rod",
        "reactor_heat_vent",
    ] {
        api.register(registry, &format!("create_new_age:{id}"), read)?;
    }
    Ok(())
}

fn numeric(tag: &Tag, key: &str) -> f64 {
    match tag.get(key) {
        Some(Nbt::Long(v)) => *v as f64,
        Some(Nbt::Int(v)) => f64::from(*v),
        Some(Nbt::Float(v)) if v.is_finite() => f64::from(*v),
        Some(Nbt::Double(v)) if v.is_finite() => *v,
        _ => 0.,
    }
}

fn formatted(mut n: f64, decimal: bool) -> String {
    let suffixes = ["", "K", "M", "B", "T", "Q"];
    let mut i = 0;
    while n >= 1000. && i + 1 < suffixes.len() {
        n /= 1000.;
        i += 1;
    }
    if decimal || (i > 0 && n.fract() != 0.) {
        format!("{n:.1}{}", suffixes[i])
    } else {
        format!("{n:.0}{}", suffixes[i])
    }
}

fn text(s: &str, color: u32) -> Value {
    json!({"text": s, "color": color})
}
fn row(indent: u8, parts: Vec<Value>) -> Value {
    json!({"indent": indent, "parts": parts})
}
fn translated(key: &str, fallback: &str, color: u32, args: &[String]) -> Value {
    json!({"key": key, "fallback": fallback, "color": color, "args": args})
}
fn part(key: &str, fallback: &str, color: u32, args: &[String]) -> Value {
    translated(
        &format!("create.tooltip.create_new_age.{key}"),
        fallback,
        color,
        args,
    )
}
fn label(rows: &mut Vec<Value>, indent: u8, key: &str, fallback: &str, color: u32) {
    rows.push(row(indent, vec![part(key, fallback, color, &[])]));
}
fn metric(
    rows: &mut Vec<Value>,
    indent: u8,
    key: &str,
    fallback: &str,
    n: f64,
    unit: &str,
    decimal: bool,
) {
    label(rows, indent, key, fallback, GRAY);
    let (key, format) = match unit {
        "energy" => ("energy_per_tick", "%s ⚡/t"),
        "heat" => ("temperature", "%s ˚T"),
        _ => ("temperature.ps", "%s ˚T/s"),
    };
    rows.push(row(
        indent + 1,
        vec![part(key, format, AQUA, &[formatted(n, decimal)])],
    ));
}
fn storage(rows: &mut Vec<Value>, energy: f64, cap: f64) {
    label(rows, 0, "energy_stored", "Energy Stored:", GRAY);
    rows.push(row(
        1,
        vec![part(
            "energy_storage",
            "%s ⚡ / %s ⚡",
            AQUA,
            &[formatted(energy, false), formatted(cap, false)],
        )],
    ));
}
fn heat(rows: &mut Vec<Value>, actual: f64, max: f64, tiers: &[f64], tier_heat: f64) {
    let color = if max < 0. {
        AQUA
    } else if actual >= max {
        0xaa0000
    } else if actual >= max * 0.9 {
        0xff5555
    } else if actual >= max * 0.75 {
        0xffaa00
    } else if actual >= max * 0.65 {
        0xffff55
    } else {
        AQUA
    };
    rows.push(row(
        1,
        vec![
            part("temperature", "%s ˚T", color, &[formatted(actual, true)]),
            text(" / ", DARK),
            part(
                "temperature",
                "%s ˚T",
                DARK,
                &[if max > 0. {
                    formatted(max, true)
                } else {
                    "∞".into()
                }],
            ),
        ],
    ));
    for (i, &tier) in tiers.iter().enumerate() {
        let active = tier <= tier_heat && tiers.get(i + 1).is_none_or(|next| tier_heat < *next);
        let color = if active { GRAY } else { DARK };
        let mut parts = Vec::new();
        if active {
            parts.push(text("> ", color));
        }
        parts.push(part(
            "temperature",
            "%s ˚T",
            color,
            &[formatted(tier, true)],
        ));
        rows.push(row(if active { 0 } else { 2 }, parts));
    }
}
fn kinetic(rows: &mut Vec<Value>, capacity: bool, amount: f64) {
    if !*STRESS_ENABLED.get().unwrap_or(&true) {
        return;
    }
    let (header, header_text, key, name) = if capacity {
        (
            "create.gui.goggles.generator_stats",
            "Generator Stats:",
            "create.tooltip.capacityProvided",
            "Kinetic Stress Capacity:",
        )
    } else {
        (
            "create.gui.goggles.kinetic_stats",
            "Kinetic Stats:",
            "create.tooltip.stressImpact",
            "Kinetic Stress Impact:",
        )
    };
    rows.push(row(0, vec![translated(header, header_text, WHITE, &[])]));
    rows.push(row(0, vec![translated(key, name, GRAY, &[])]));
    rows.push(row(
        1,
        vec![
            json!({"number": amount, "color": AQUA}),
            text(" ", AQUA),
            translated("create.generic.unit.stress", "su", AQUA, &[]),
            text(" ", DARK),
            translated(
                "create.gui.goggles.at_current_speed",
                "at current speed",
                DARK,
                &[],
            ),
        ],
    ));
}

fn rows(world: World<'_>, context: &Context) -> Option<Vec<Value>> {
    let content = *CONTENT.get()?;
    let state = content.describe_state(context.state)?;
    let id = state.split('[').next()?.strip_prefix("create_new_age:")?;
    // SAFETY: the context's canonical NBT is borrowed for this callback.
    let tag: Tag = fastnbt::from_bytes(unsafe { context.nbt.bytes() }).ok()?;
    let cfg = crate::config::get();
    let n = |key| numeric(&tag, key);
    let rpm = || {
        KINETICS
            .get()
            .and_then(|k| k.read(world, context.position))
            .map_or(0., |r| f64::from(r.rpm.abs()))
    };
    let mut out = Vec::new();
    match id {
        "electrical_connector" => {
            label(&mut out, 0, "connector_info", "Connector Info:", WHITE);
            label(&mut out, 0, "mode", "Mode:", GRAY);
            let (key, fallback) = if state.contains("mode=pull") {
                ("connector_mode.pull", "Pull")
            } else {
                ("connector_mode.inert", "Inert")
            };
            label(&mut out, 1, key, fallback, AQUA);
        }
        "carbon_brushes" => {
            label(&mut out, 0, "energy_stats", "Energy Stats:", WHITE);
            metric(
                &mut out,
                0,
                "energy_output",
                "Energy Output:",
                n("lastOutput"),
                "energy",
                false,
            );
        }
        "generator_coil" => {
            let (plain, stress) =
                crate::machines::tooltip_coil_stress(world, context.position, context.incarnation)?;
            label(&mut out, 1, "efficiency", "Efficiency:", GRAY);
            let efficiency = if stress > 0. {
                (stress - plain) / stress * 100.
            } else {
                0.
            };
            out.push(row(
                2,
                vec![part("percent", "%s%%", AQUA, &[format!("{efficiency:.1}")])],
            ));
            kinetic(&mut out, false, f64::from(stress) * rpm());
        }
        "street_light" => storage(&mut out, n("energy"), cfg.light_capacity as f64),
        "basic_energiser" | "advanced_energiser" | "reinforced_energiser" => {
            let tier = match id {
                "basic_energiser" => 0,
                "advanced_energiser" => 1,
                _ => 2,
            };
            label(&mut out, 0, "energy_stats", "Energy Stats:", WHITE);
            storage(&mut out, n("Energy"), [10000., 100000., 1000000.][tier]);
            if tag.contains_key("LastCharged") {
                metric(
                    &mut out,
                    0,
                    "energy_usage",
                    "Energy Usage:",
                    n("LastCharged"),
                    "energy",
                    false,
                );
            }
            kinetic(
                &mut out,
                false,
                f64::from(crate::release_stress::impact(id)) * rpm(),
            );
        }
        "basic_motor" | "advanced_motor" | "reinforced_motor" => {
            let cap =
                crate::motors::tooltip_capacity(content, world, context.position, context.state)?;
            storage(&mut out, n("energy"), cap as f64);
            metric(&mut out, 0, "using", "Using:", n("eUse"), "energy", false);
            kinetic(&mut out, true, n("actualStress"));
        }
        "heat_pump" => metric(&mut out, 1, "pump", "Pumping:", n("last"), "rate", true),
        "heater" => {
            let level = ["none", "smouldering", "fading", "kindled", "seething"]
                .iter()
                .position(|s| state.contains(&format!("blaze={s}")))
                .unwrap_or(0);
            let tiers = [50., 100., 400., 500.].map(|v| v * cfg.heater_heat);
            let release = if level == 0 { 0. } else { tiers[level - 1] };
            heat(
                &mut out,
                n("heat"),
                10000. * cfg.overheating,
                &tiers,
                release,
            );
            metric(
                &mut out,
                1,
                "releasing",
                "Releasing:",
                release,
                "rate",
                true,
            );
        }
        "stirling_engine" => {
            heat(
                &mut out,
                n("heat"),
                10000. * cfg.overheating,
                &[50., 100.],
                n("heat"),
            );
            metric(
                &mut out,
                1,
                "using",
                "Using:",
                n("gSpeed") * 3.125,
                "rate",
                true,
            );
            kinetic(
                &mut out,
                true,
                n("gSpeed").abs() * f64::from(crate::release_stress::STIRLING_ENGINE_CAPACITY),
            );
        }
        "heat_pipe"
        | "basic_solar_heating_plate"
        | "advanced_solar_heating_plate"
        | "reactor_rod"
        | "reactor_heat_vent" => {
            heat(
                &mut out,
                n("heat"),
                (if id == "reactor_rod" { 26000. } else { 10000. }) * cfg.overheating,
                &[],
                0.,
            );
            match id {
                "heat_pipe" if n("generating") > 0.05 => metric(
                    &mut out,
                    1,
                    "generating",
                    "Generating:",
                    n("generating"),
                    "rate",
                    true,
                ),
                "basic_solar_heating_plate" | "advanced_solar_heating_plate" => metric(
                    &mut out,
                    1,
                    "generating",
                    "Generating:",
                    n("last"),
                    "rate",
                    true,
                ),
                "reactor_rod" => {
                    metric(
                        &mut out,
                        1,
                        "generating",
                        "Generating:",
                        n("last") * 20.,
                        "rate",
                        true,
                    );
                    label(&mut out, 1, "fuel_ticks_left", "Fuel Ticks Left:", GRAY);
                    out.push(row(2, vec![text(&formatted(n("fuel"), true), AQUA)]));
                }
                "reactor_heat_vent" => metric(
                    &mut out,
                    1,
                    "extracting",
                    "Extracting:",
                    n("extract"),
                    "heat",
                    true,
                ),
                _ => {}
            }
        }
        _ => return None,
    }
    Some(out)
}

unsafe extern "C" fn read(context: *const Context, sink: abi::Sink) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the host supplies a live, borrowed context and sink.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        if context.size < std::mem::size_of::<Context>() {
            return false;
        }
        // SAFETY: the world is borrowed for this synchronous read-only callback.
        let Some(rows) =
            (unsafe { services::with_borrowed_world(context.world, |world| rows(world, context)) })
                .flatten()
        else {
            return false;
        };
        let Ok(bytes) = serde_json::to_vec(&json!({"lines": rows})) else {
            return false;
        };
        // SAFETY: the host copies the bytes before the callback returns.
        unsafe { block_tooltips::emit(sink, &bytes) }
    }))
    .unwrap_or(false)
}
