//! ArrowOfVenomEntity from the 0.9.88 release.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{ENTITY_LIVING, Entity},
    items::{self, ArrowAmmo},
    stacks::ItemDisplay,
};

use crate::{
    EFFECTS, ENTITIES, MOBS, ivy, vfx,
    visuals::{DISPLAYS, display_tick},
};
use fastnbt::Value;

pub const ID: &str = "saintsdragons:arrow_of_venom";
const VELOCITY_MULTIPLIER: f32 = 1.35;
const WATER_INERTIA: f64 = 1.0;
const POISON_TICKS: i32 = 30 * 20;
const BLINDNESS_TICKS: i32 = 5 * 20;
const NEUTRALIZE_TICKS: i32 = 30 * 20;

static AMMO: OnceLock<ArrowAmmo> = OnceLock::new();

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = AMMO.set(items::require_arrow_ammo()?);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    AMMO.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .bind(reg, ID, VELOCITY_MULTIPLIER, WATER_INERTIA, after_hurt)?;
    EFFECTS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .arrow_lifecycle(reg, ID, tick, before_impact)
}

fn before_impact(world: World<'_>, arrow: Entity<'_>, target: Option<Entity<'_>>) -> bool {
    let (Some(target), Some(owner), Some(entities), Some(mobs)) = (
        target,
        crate::combat::projectile_owner_in_world(world, arrow),
        ENTITIES.get(),
        MOBS.get(),
    ) else {
        return false;
    };
    if target
        .view()
        .is_none_or(|view| view.kind & ENTITY_LIVING == 0)
    {
        return false;
    }
    entities
        .with_entity(world, owner, |owner| {
            mobs.kind(owner) == Some(ivy::KIND) && !ivy::enemy(world, owner, target)
        })
        .unwrap_or(false)
}

struct Visual {
    display: i32,
    impacted: bool,
    last_seen: u64,
}

static VISUALS: LazyLock<Mutex<HashMap<(&'static str, i32), Visual>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn visual_stack(arrow: i32, impacted: bool) -> Vec<u8> {
    vfx::stack(
        vfx::VENOM_ARROW,
        HashMap::from([
            (
                "moddedmc:rig_clip".to_owned(),
                Value::String(if impacted { "impact" } else { "idle" }.to_owned()),
            ),
            ("moddedmc:rig_mount".to_owned(), Value::Int(arrow)),
        ]),
    )
}

fn tick(world: World<'_>, arrow: Entity<'_>, impacted: bool) {
    if !cfg!(feature = "original-assets") {
        return;
    }
    let (Some(displays), Some(dimension), Some(view)) =
        (DISPLAYS.get(), world.dimension_id(), arrow.view())
    else {
        return;
    };
    let now = display_tick(world);
    let (sy, cy) = (view.yaw.to_radians() * 0.5).sin_cos();
    let (sp, cp) = (-view.pitch.to_radians() * 0.5).sin_cos();
    let frame = ItemDisplay {
        position: view.position,
        rotation: [cy * sp, sy * cp, -sy * sp, cy * cp],
        scale: 1.0,
        context: 0,
        interpolation: 1,
    };
    let key = (dimension, arrow.id());
    let mut visuals = VISUALS.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(visual) = visuals.get_mut(&key)
        && displays.update(world, visual.display, &frame)
    {
        if impacted != visual.impacted
            && displays.set_item(world, visual.display, &visual_stack(arrow.id(), impacted))
        {
            visual.impacted = impacted;
        }
        visual.last_seen = now;
        return;
    }
    if let Some(display) = displays.spawn_item(world, &visual_stack(arrow.id(), impacted), &frame) {
        visuals.insert(
            key,
            Visual {
                display,
                impacted,
                last_seen: now,
            },
        );
    }
}

pub fn sweep(world: World<'_>) {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let now = display_tick(world);
    VISUALS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .retain(|(dim, _), visual| {
            if *dim == dimension && now.saturating_sub(visual.last_seen) > 2 {
                displays.remove(world, visual.display);
                false
            } else {
                true
            }
        });
}

fn after_hurt(_item: &str, target: Entity<'_>) {
    apply_venom(target);
}

pub(crate) fn apply_venom(target: Entity<'_>) {
    if let Some(mobs) = MOBS.get() {
        mobs.reset_hurt_cooldown(target);
        if mobs.kind(target) == Some("saintsdragons:volitans") {
            crate::combat_volitans::neutralize_venom(target, NEUTRALIZE_TICKS);
        }
    }
    target.add_effect("minecraft:poison", POISON_TICKS, 1, false, true);
    target.add_effect("minecraft:blindness", BLINDNESS_TICKS, 0, false, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn venom_arrow_uses_distinct_flight_and_impact_clips() {
        for (impacted, clip) in [(false, "idle"), (true, "impact")] {
            let stack: HashMap<String, Value> =
                fastnbt::from_bytes(&visual_stack(42, impacted)).unwrap();
            let Value::Compound(components) = &stack["components"] else {
                panic!("missing components")
            };
            let Value::Compound(data) = &components["minecraft:custom_data"] else {
                panic!("missing custom data")
            };
            assert_eq!(data["moddedmc:rig_clip"], Value::String(clip.into()));
            assert_eq!(data["moddedmc:rig_mount"], Value::Int(42));
        }
    }
}
