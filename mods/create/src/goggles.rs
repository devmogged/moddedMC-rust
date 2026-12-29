//! Engineer's Goggles and Create's read-only machine information.
use crate::release_item_stack_limits::GOGGLES_STACK_LIMIT;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    block_tooltips::{self, BlockTooltips, Context},
    content::World,
    items::{self, Item},
    mobs,
    services::curios,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

pub(crate) const ID: &str = "create:goggles";
/// The Curios slot type the release tags goggles for.
const CURIOS_SLOT: &str = "head";
/// The host inspects goggle hovers every other tick; reading worn slots on the others is waste.
const INSPECT_INTERVAL: u64 = 2;
static TOOLTIPS: OnceLock<BlockTooltips> = OnceLock::new();
static MOBS: OnceLock<Option<mobs::Mobs>> = OnceLock::new();

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = TOOLTIPS.set(block_tooltips::require()?);
    Ok(())
}

pub(crate) fn register_providers(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    TOOLTIPS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(registry, "", read)
}

pub(crate) fn tick(world: World<'_>, time: u64) {
    if !time.is_multiple_of(INSPECT_INTERVAL) {
        return;
    }
    let Some(tooltips) = TOOLTIPS.get() else {
        return;
    };
    let wearers = curios_wearers(world);
    tooltips.update_worn(world, time, ID, &wearers);
}

#[derive(Deserialize)]
struct StackId {
    id: String,
}

/// GogglesItem.isWearingGoggles also accepts goggles worn through Curios (CuriosCompat); the
/// release tags them for the head slot.
fn curios_wearers(world: World<'_>) -> Vec<[u8; 16]> {
    let (Some(table), Some(entities)) = (curios::lookup(), crate::ENTITIES.get()) else {
        return Vec::new();
    };
    let players = entities.players(world);
    if players.is_empty() {
        return Vec::new();
    }
    let Some(mobs) = *MOBS.get_or_init(|| mobs::require().ok()) else {
        return Vec::new();
    };
    players
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |player| mobs.uuid(player))
                .flatten()
        })
        .filter(|uuid| {
            table
                .equipped(world, uuid, CURIOS_SLOT)
                .iter()
                .any(|(_, stack)| {
                    fastnbt::from_bytes::<StackId>(stack).is_ok_and(|stack| stack.id == ID)
                })
        })
        .collect()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // The released goggles have no armor attribute or durability and equip in
    // the head slot. The vanilla equippable component supplies the swap behavior.
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "components": {
            "minecraft:max_stack_size": GOGGLES_STACK_LIMIT,
            "minecraft:equippable": {"slot": "head", "equip_sound": "minecraft:item.armor.equip_generic"}
        }
    })).map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: ID,
                display_name: "Engineer's Goggles",
                carrier: "minecraft:paper",
                model: "create:item/goggles",
            },
            &defaults,
        )
}

const WHITE: u32 = 0xffffff;
const GRAY: u32 = 0xaaaaaa;
const DARK: u32 = 0x555555;
const AQUA: u32 = 0x55ffff;
const GOLD: u32 = 0xffaa00;
const GREEN: u32 = 0x55ff55;
const BLUE: u32 = 0x5555ff;

fn translated(key: &str, fallback: &str, color: u32) -> Value {
    json!({"key": key, "fallback": fallback, "color": color})
}

fn text(text: &str, color: u32) -> Value {
    json!({"text": text, "color": color})
}

fn number(number: f64, color: u32) -> Value {
    json!({"number": number, "color": color})
}

fn row(indent: u8, parts: Vec<Value>) -> Value {
    json!({"indent": indent, "parts": parts})
}

fn label(key: &str, fallback: &str, color: u32) -> Value {
    row(0, vec![translated(key, fallback, color)])
}

fn stress_value(value: f32) -> Value {
    row(
        1,
        vec![
            number(f64::from(value), AQUA),
            text(" ", AQUA),
            translated("create.generic.unit.stress", "su", AQUA),
            text(" ", DARK),
            translated(
                "create.gui.goggles.at_current_speed",
                "at current speed",
                DARK,
            ),
        ],
    )
}

fn kinetic_rows(be: &crate::kinetics::Be, pos: moddedmc_api::Pos) -> Vec<Value> {
    let stress_enabled = crate::server_settings::stress_enabled();
    let mut rows = Vec::new();
    let impact = be.effective_impact(pos);
    if stress_enabled && impact > 0.0 {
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
        rows.push(stress_value(impact * be.speed.abs()));
    }
    if stress_enabled && be.kind.capacity() > 0.0 {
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
        rows.push(stress_value(
            be.kind.capacity() * be.generated_speed().abs(),
        ));
    }
    if let crate::kinetics::Kind::Gauge(gauge) = be.kind {
        use crate::kinetic_gauge::GaugeType;
        if gauge.kind == GaugeType::Stress && !stress_enabled {
            return rows;
        }
        rows.push(label(
            "create.gui.gauge.info_header",
            "Gauge Information:",
            WHITE,
        ));
        match gauge.kind {
            GaugeType::Speed => speed_rows(be, &mut rows),
            GaugeType::Stress => stress_rows(be, &mut rows),
        }
    }
    rows
}

fn gauge_bar(filled: usize, color: u32) -> Value {
    text(
        &format!(" {}{} ", "█".repeat(filled), "▒".repeat(3 - filled)),
        color,
    )
}

fn speed_rows(be: &crate::kinetics::Be, rows: &mut Vec<Value>) {
    let speed = be.speed.abs();
    let level = crate::kinetic_gauge::speed_level(speed);
    let (key, fallback, color) = [
        ("none", "None", DARK),
        ("slow", "Slow", GREEN),
        ("medium", "Moderate", AQUA),
        ("fast", "Fast", 0xff55ff),
    ][level];
    let color = if be.overstressed { DARK } else { color };
    rows.push(label(
        "create.gui.speedometer.title",
        "Rotation Speed",
        GRAY,
    ));
    rows.push(row(
        0,
        vec![
            gauge_bar(level, color),
            translated(
                &format!("create.tooltip.speedRequirement.{key}"),
                fallback,
                color,
            ),
            text(" (", color),
            number(f64::from(speed), color),
            text(" ", color),
            translated("create.generic.unit.rpm", "RPM", color),
            text(") ", color),
        ],
    ));
}

fn stress_rows(be: &crate::kinetics::Be, rows: &mut Vec<Value>) {
    rows.push(label(
        "create.gui.stressometer.title",
        "Network Stress",
        GRAY,
    ));
    if be.speed == 0.0 {
        rows.push(row(
            0,
            vec![
                gauge_bar(0, DARK),
                translated("create.gui.stressometer.no_rotation", "No Rotation", DARK),
            ],
        ));
        return;
    }
    let capacity = f64::from(be.capacity);
    let stress = f64::from(be.stress);
    let fraction = stress / if capacity == 0.0 { 1.0 } else { capacity };
    let (key, fallback, color, filled) = if fraction > 1.0 {
        ("overstressed", "Overstressed", 0xff5555, 3)
    } else if fraction > 0.75 {
        ("high", "High", GOLD, 3)
    } else if fraction > 0.5 {
        ("medium", "Moderate", 0xffff55, 2)
    } else {
        ("low", "Low", GREEN, 1)
    };
    rows.push(row(
        0,
        vec![
            gauge_bar(filled, color),
            translated(
                &format!("create.tooltip.stressImpact.{key}"),
                fallback,
                color,
            ),
            text(&format!(" ({}%) ", (fraction * 100.0) as i32), color),
        ],
    ));
    rows.push(label(
        "create.gui.stressometer.capacity",
        "Remaining Capacity",
        GRAY,
    ));
    let remaining = capacity - stress;
    let mut parts = vec![
        number(remaining, color),
        translated("create.generic.unit.stress", "su", color),
    ];
    if remaining != capacity {
        parts.extend([
            text(" / ", GRAY),
            number(capacity, DARK),
            translated("create.generic.unit.stress", "su", DARK),
        ]);
    }
    rows.push(row(1, parts));
}

fn name(id: &str, category: &str) -> Value {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let fallback = path.replace(['_', '/'], " ");
    translated(
        &format!("{category}.{namespace}.{}", path.replace('/', ".")),
        &fallback,
        GRAY,
    )
}

fn fluid_name(id: &str) -> Value {
    name(
        id,
        if id.starts_with("minecraft:") {
            "block"
        } else {
            "fluid"
        },
    )
}

fn mb(color: u32) -> Value {
    translated("create.generic.unit.millibuckets", "mB", color)
}

fn rows(world: World<'_>, context: &Context) -> Option<Vec<Value>> {
    let desc = crate::CONTENT.get()?.describe_state(context.state)?;
    let block = desc.split('[').next()?;
    if block == "create:analog_lever" {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Lever {
            #[serde(rename = "State")]
            strength: i32,
        }
        // SAFETY: the provider context lends the canonical NBT for this call.
        let lever: Lever = fastnbt::from_bytes(unsafe { context.nbt.bytes() }).ok()?;
        return Some(vec![row(
            0,
            vec![json!({
                "key": "create.tooltip.analogStrength",
                "fallback": "Analog Strength: %s/15",
                "args": [lever.strength.clamp(0, 15)],
                "color": WHITE
            })],
        )]);
    }
    if block == crate::basin::ID {
        // SAFETY: the provider context lends the canonical NBT for this call.
        let (items, fluids) =
            crate::basin::Basin::tooltip_contents(unsafe { context.nbt.bytes() })?;
        if items.is_empty() && fluids.is_empty() {
            return None;
        }
        let mut rows = vec![label(
            "create.gui.goggles.basin_contents",
            "Basin Contents:",
            WHITE,
        )];
        for item in items {
            let category = if crate::CONTENT.get()?.state(&item.id).is_some() {
                "block"
            } else {
                "item"
            };
            rows.push(row(
                1,
                vec![
                    name(&item.id, category),
                    text(" x", GREEN),
                    number(f64::from(item.amount), GREEN),
                ],
            ));
        }
        for fluid in fluids {
            rows.push(row(
                1,
                vec![
                    fluid_name(&fluid.id),
                    text(" ", GRAY),
                    number(f64::from(fluid.amount), BLUE),
                    text(" ", BLUE),
                    mb(BLUE),
                ],
            ));
        }
        return Some(rows);
    }
    if matches!(
        block,
        "create:fluid_tank" | "create:item_drain" | "create:spout"
    ) {
        let tank = match block {
            "create:item_drain" => crate::fluids::item_drain::load(world, context.position),
            "create:spout" => crate::fluids::spout::load_tank(world, context.position),
            _ => {
                let owner = crate::fluids::tank_runtime::controller(world, context.position)?;
                if crate::with_world(world, |kinetics| kinetics.boilers.active(owner)) {
                    return boiler_rows(world, owner);
                }
                crate::fluids::tank_runtime::load(world, owner)
            }
        }?;
        let mut rows = vec![label(
            "create.gui.goggles.fluid_container",
            "Fluid Container Info:",
            WHITE,
        )];
        if let Some(fluid) = tank.fluid() {
            rows.push(row(1, vec![fluid_name(&fluid.id)]));
        } else {
            // The released single-tank provider reports capacity alone when empty.
            rows.push(row(
                1,
                vec![
                    translated(
                        "create.gui.goggles.fluid_container.capacity",
                        "Capacity: ",
                        GRAY,
                    ),
                    number(f64::from(tank.capacity()), GOLD),
                    text(" ", GOLD),
                    mb(GOLD),
                ],
            ));
            return Some(rows);
        }
        rows.push(row(
            1,
            vec![
                number(f64::from(tank.amount()), GOLD),
                text(" ", GOLD),
                mb(GOLD),
                text(" / ", DARK),
                number(f64::from(tank.capacity()), DARK),
                text(" ", DARK),
                mb(DARK),
            ],
        ));
        return Some(rows);
    }
    crate::with_world(world, |kinetics| {
        kinetics
            .get(context.position)
            .map(|be| kinetic_rows(be, context.position))
    })
}

fn boiler_rows(world: World<'_>, owner: moddedmc_api::Pos) -> Option<Vec<Value>> {
    let boiler = crate::with_world(world, |kinetics| kinetics.boilers.tooltip(world, owner))?;
    let [size, water, heat] = boiler.levels;
    let min = size.min(water).min(heat);
    let max = size.max(water).max(heat);
    let status = if boiler.passive {
        translated("create.boiler.passive", "Passive", GREEN)
    } else if min == 0 {
        translated("create.boiler.idle", "Idle", GREEN)
    } else if min == 18 {
        translated("create.boiler.max_lvl", "Max", GREEN)
    } else {
        json!({"key":"create.boiler.lvl","fallback":"Lvl %s","args":[min],"color":GREEN})
    };
    let mut rows = vec![row(
        0,
        vec![
            json!({"key":"create.boiler.status","fallback":"Boiler Status:  %s","args":[""],"color":WHITE}),
            status,
        ],
    )];
    for (key, fallback, dots, value) in [
        ("size", "Size", ".......", size),
        ("water", "Water", "...", water),
        ("heat", "Heat", "......", heat),
    ] {
        let pad = (18 - max).min((max / 5 + 1) * 5 - max);
        rows.push(row(
            1,
            vec![
                translated(&format!("create.boiler.{key}"), fallback, GRAY),
                translated(&format!("create.boiler.{key}_dots"), dots, DARK),
                text(&"|".repeat(min.saturating_sub(1) as usize), 0x00aa00),
                text(if min > 0 { "|" } else { "" }, GREEN),
                text(&"|".repeat((value - min) as usize), 0x00aa00),
                text(&"|".repeat((max - value) as usize), 0xaa0000),
                text(&"|".repeat(pad as usize), DARK),
            ],
        ));
    }
    if boiler.engines > 0 {
        rows.push(row(0, vec![]));
        if size > 0 && water == 0 && heat > 0 {
            rows.push(label(
                "create.boiler.water_input_rate",
                "Water input rate",
                GRAY,
            ));
            rows.push(row(1, vec![
                number(f64::from(boiler.supply), BLUE), mb(BLUE), text(" / ", GRAY),
                json!({"key":"create.boiler.per_tick","fallback":"%s per Tick","args":["10mB"],"color":DARK}),
            ]));
        } else {
            rows.push(label(
                "create.tooltip.capacityProvided",
                "Kinetic Stress Capacity:",
                GRAY,
            ));
            let via = if boiler.engines == 1 {
                translated("create.boiler.via_one_engine", "via 1 engine", DARK)
            } else {
                json!({"key":"create.boiler.via_engines","fallback":"via %s engines","args":[boiler.engines],"color":DARK})
            };
            rows.push(row(
                1,
                vec![
                    number(f64::from(boiler.capacity), AQUA),
                    translated("create.generic.unit.stress", "su", AQUA),
                    text(" ", DARK),
                    via,
                ],
            ));
        }
    }
    Some(rows)
}

unsafe extern "C" fn read(context: *const Context, sink: abi::Sink) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the host lends the provider context for this call.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        if context.size < size_of::<Context>() {
            return false;
        }
        // SAFETY: the host lends a live world for synchronous read-only queries.
        let Some(rows) = (unsafe {
            moddedmc_api::services::with_borrowed_world(context.world, |world| rows(world, context))
        })
        .flatten() else {
            return false;
        };
        if rows.is_empty() {
            return false;
        }
        let Ok(bytes) = serde_json::to_vec(&json!({"lines": rows})) else {
            return false;
        };
        // SAFETY: the host sink copies these bytes before returning.
        unsafe { block_tooltips::emit(sink, &bytes) }
    }))
    .unwrap_or(false)
}

#[cfg(test)]
mod stack_limit_tests {
    use super::*;

    #[test]
    fn released_goggles_stack_component_keeps_the_existing_value() {
        assert_eq!(
            fastnbt::nbt!({"minecraft:max_stack_size": GOGGLES_STACK_LIMIT}),
            fastnbt::nbt!({"minecraft:max_stack_size": 1i32})
        );
    }
}
