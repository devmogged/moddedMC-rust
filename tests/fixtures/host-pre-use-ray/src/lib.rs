use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    interaction::{self, InteractionExtension, PreUseRay},
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

static CLAIMED: AtomicU64 = AtomicU64::new(0);

// One independent package per lane. Intersection with the clipped segment,
// not with the infinite look vector, is essential for the negative cases.
fn intersects(eye: [f64; 3], end: [f64; 3], center: [f64; 3]) -> bool {
    let (mut enter, mut exit): (f64, f64) = (0.0, 1.0);
    for axis in 0..3 {
        let delta = end[axis] - eye[axis];
        let low = center[axis] - 0.25;
        let high = center[axis] + 0.25;
        if delta.abs() < 1e-9 {
            if eye[axis] < low || eye[axis] > high {
                return false;
            }
        } else {
            let a = (low - eye[axis]) / delta;
            let b = (high - eye[axis]) / delta;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
        }
        if enter > exit {
            return false;
        }
    }
    true
}

fn ray(event: &PreUseRay<'_>) -> bool {
    let held = if event.stack_nbt.is_empty() {
        "empty".to_string()
    } else {
        let Ok(Value::Compound(stack)) = fastnbt::from_bytes::<Value>(event.stack_nbt) else {
            return false;
        };
        let Some(Value::String(id)) = stack.get("id") else {
            return false;
        };
        id.clone()
    };
    // The bot fixture is far from spawn; the graphical fixture is near origin
    // so its initial chunk subscription can settle before input is exercised.
    let base = if event.eye[0] >= 3000.0 { 3100 } else { 0 };
    let lane = (event.eye[0].floor() as i32) - base;
    if !(0..=7).contains(&lane) {
        return false;
    }
    let block = event.block.map_or_else(
        || "miss".to_string(),
        |(p, face)| format!("{},{},{}:{}", p.x, p.y, p.z, face),
    );
    let hit = if lane == 6 {
        event.may_build && block == format!("{},151,{}:2", base + 6, base + 4)
    } else {
        lane != 7
            && intersects(
                event.eye,
                event.end,
                [f64::from(base + lane) + 0.5, 151.62, f64::from(base) + 3.5],
            )
    };
    let bit = 1_u64 << lane;
    let mut handled = false;
    if hit && CLAIMED.fetch_or(bit, Ordering::AcqRel) & bit == 0 {
        let custom = Value::Compound(HashMap::from([("ray_fixture".into(), Value::Int(622))]));
        let stack = HashMap::from([
            ("id", Value::String("minecraft:emerald".into())),
            ("count", Value::Int(2)),
            (
                "components",
                Value::Compound(HashMap::from([("minecraft:custom_data".into(), custom)])),
            ),
        ]);
        handled = fastnbt::to_bytes(&stack).is_ok_and(|bytes| {
            interaction::require().is_ok_and(|api| api.give(event.player, &bytes))
        });
        if !handled {
            CLAIMED.fetch_and(!bit, Ordering::Release);
        }
    }
    moddedmc_api::info(&format!(
        "pre_use_ray lane={lane} hand={} held={held} block={block} may_build={} handled={handled}",
        if event.main_hand { "main" } else { "off" },
        event.may_build
    ));
    handled
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        moddedmc_api::content::require()?;
        moddedmc_api::entities::require()?;
        interaction::require()?.require_extension(InteractionExtension::PreUseRay)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_pre_use_ray(reg, ray)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_pre_use_ray");
