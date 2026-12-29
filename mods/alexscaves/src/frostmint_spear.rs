//! Frostmint wave and released ordinary freeze timing. The current spear wave
//! still only pushes and freezes; its released living damage and source are separate.
//! Reacting Soda uses the larger damaging wave and its own terrain profile.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    abi::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, EntityChange, SET_MOTION},
    content::World,
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment::{self, Slot},
    mobs,
    projectile_world::{self, ActorProjectileContact},
};

const DIAMETER: f64 = 4.;
const SODA_POWER: f32 = 4.;
const TERRAIN_STOP: &str = "alexscaves:unmovable";
// The ordinary released Entity and current native owner both require 140 ticks.
// Frostmint assigns the threshold plus its bonus, not the prior frozen value.
const ORDINARY_FREEZE_THRESHOLD: i32 = 140;
const FREEZE_TICKS: i32 = ORDINARY_FREEZE_THRESHOLD + 200;
pub(crate) const ID: &str = "alexscaves:frostmint_spear";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Freezing)?;
    equipment::require()?.require_living_slot_wear()?;
    effects::require()?.require_game_events()
}

pub(crate) fn freeze(target: Entity<'_>) {
    if target.ticks_frozen().is_some() {
        target.set_ticks_frozen(FREEZE_TICKS);
    }
}

fn samples(step: f64) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(0.), move |last| Some(last + step)).take_while(|v| *v <= 1.)
}

pub(crate) fn exposure(
    world: World<'_>,
    contact: ActorProjectileContact,
    center: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
) -> f64 {
    let extent: [f64; 3] = std::array::from_fn(|i| max[i] - min[i]);
    let [dx, dy, dz] = extent.map(|v| 1. / (v * 2. + 1.));
    if [dx, dy, dz].iter().any(|v| !v.is_finite() || *v <= 0.) {
        return 0.;
    }
    let offset = |step: f64| (1. - (1. / step).floor() * step) / 2.;
    let x_pad = offset(dx);
    let z_pad = offset(dz);
    let (mut seen, mut total) = (0, 0);
    for x in samples(dx) {
        for y in samples(dy) {
            for z in samples(dz) {
                let point = [
                    min[0] + x * extent[0] + x_pad,
                    min[1] + y * extent[1],
                    min[2] + z * extent[2] + z_pad,
                ];
                if contact.sweep(world, point, center).is_none() {
                    seen += 1;
                }
                total += 1;
            }
        }
    }
    f64::from(seen as f32 / total as f32)
}

fn damage(exposure: f64, diameter: f64) -> f32 {
    (((exposure * exposure + exposure) / 2. * 7. * diameter) + 1.) as i32 as f32
}

fn blast_level(data: &[u8]) -> Option<i32> {
    let Value::Compound(stack) = fastnbt::from_bytes(data).ok()? else {
        return None;
    };
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let Value::Compound(enchantments) = components.get("minecraft:enchantments")? else {
        return None;
    };
    let levels = match enchantments.get("levels") {
        Some(Value::Compound(levels)) => levels,
        _ => enchantments,
    };
    match levels.get("minecraft:blast_protection")? {
        Value::Byte(v) => Some(i32::from(*v)),
        Value::Short(v) => Some(i32::from(*v)),
        Value::Int(v) => Some(*v),
        _ => None,
    }
}

pub(crate) fn blast_knockback(target: Entity<'_>, strength: f64) -> f64 {
    let Ok(api) = equipment::require() else {
        return strength;
    };
    let level = [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head]
        .into_iter()
        .filter_map(|slot| blast_level(&api.living_slot_stack(target, slot)?))
        .max()
        .unwrap_or(0)
        .max(0);
    strength * (1. - f64::from(level as f32 * 0.15_f32))
}

pub(crate) fn explode(world: World<'_>, spear: Entity<'_>, center: [f64; 3]) {
    if let Ok(fx) = effects::require() {
        fx.emit_game_event(world, "minecraft:explode", center, Some(spear.id()));
    }
    wave(world, Some(spear.id()), center, DIAMETER, false);
}

pub(crate) fn soda_burst(world: World<'_>, source: Option<i32>, center: [f64; 3]) {
    let Ok(native) = effects::require_world_explosion() else {
        return;
    };
    wave(world, source, center, f64::from(SODA_POWER) * 2., true);
    native.fluid_transparent_terrain(world, center, SODA_POWER, TERRAIN_STOP);
}

fn wave(world: World<'_>, source: Option<i32>, center: [f64; 3], diameter: f64, damaging: bool) {
    let (Ok(entities), Ok(mobs), Ok(contact), Ok(fx)) = (
        entities::require(),
        mobs::require(),
        projectile_world::require_actor_contact(),
        effects::require(),
    ) else {
        return;
    };
    fx.particles(world, "minecraft:snowflake", center, [0.34; 3], 0.13, 18);
    let min = center.map(|v| (v - diameter - 1.).floor());
    let max = center.map(|v| (v + diameter + 1.).floor());
    for id in entities.entities_matching(world, min, max, source.unwrap_or(-1), 0) {
        entities.with_entity(world, id, |target| {
            let (Some(view), Some(body)) = (target.view(), target.body()) else {
                return;
            };
            if crate::mob_catalog::logical_entity_id(target) == "minecraft:enderman"
                || (view.kind & ENTITY_PLAYER != 0 && mobs.game_mode(target) == Some(3))
                || target.flags() & ENTITY_ALIVE == 0
            {
                return;
            }
            let delta: [f64; 3] = std::array::from_fn(|i| view.position[i] - center[i]);
            let distance = delta.into_iter().map(|v| v * v).sum::<f64>().sqrt();
            if distance > diameter {
                return;
            }
            let jitter = || f64::from(world.random_float().unwrap_or(0.5) - 0.5);
            let shifted = [
                delta[0] + jitter(),
                delta[1] + target.eye_height().unwrap_or(0.),
                delta[2] + jitter(),
            ];
            let length = shifted.into_iter().map(|v| v * v).sum::<f64>().sqrt();
            if length == 0. {
                return;
            }
            let strength =
                (1. - distance / diameter) * exposure(world, contact, center, body.min, body.max);
            if damaging {
                target.hurt("minecraft:explosion", damage(strength, diameter));
            }
            let living = view.kind & (ENTITY_PLAYER | ENTITY_LIVING) != 0;
            let knockback = if living {
                blast_knockback(target, strength)
            } else {
                strength
            };
            let motion = std::array::from_fn(|i| view.motion[i] + shifted[i] / length * knockback);
            target.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..Default::default()
            });
            if living {
                // In the release this still runs when exposure is zero or
                // the native injury is rejected during a prior hit cooldown.
                freeze(target);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_grid_preserves_released_endpoints_and_minimum_damage() {
        assert_eq!(samples(0.25).collect::<Vec<_>>(), [0., 0.25, 0.5, 0.75, 1.]);
        assert_eq!(damage(0., 8.), 1.);
        assert_eq!(damage(0.5, 8.), 22.);
        assert_eq!(damage(1., 8.), 57.);
    }
}
