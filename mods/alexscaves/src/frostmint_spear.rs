//! Released FrostmintExplosion for an ordinary, loaded player-owned spear.
//! Keep the existing Soda and unsupported-owner routes separate.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    abi::{
        ENTITY_ALIVE, ENTITY_IS_PLAYER, ENTITY_LIVING, ENTITY_NON_LIVING, ENTITY_NO_PHYSICS,
        ENTITY_PLAYER, EntityChange, SET_MOTION,
    },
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
const FREEZE_TICKS: i32 = 200;
// The host's native Entity::MAX_FROZEN_TICKS, the ordinary living full-freeze threshold.
const FULL_FREEZE_TICKS: i32 = 140;
pub(crate) const ID: &str = "alexscaves:frostmint_spear";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Freezing)?;
    equipment::require()?.require_living_slot_wear()?;
    effects::require()?.require_game_events()
}

pub(crate) fn freeze(target: Entity<'_>) {
    if let Some(before) = target.ticks_frozen() {
        target.set_ticks_frozen(before.saturating_add(FREEZE_TICKS));
    }
}

pub(crate) fn ordinary_owner(owner: Entity<'_>) -> bool {
    owner.flags() & ENTITY_ALIVE != 0
        && mobs::require().is_ok_and(|mobs| mobs.game_mode(owner) == Some(0))
}

fn ordinary_living(target: Entity<'_>) -> bool {
    let flags = target.flags();
    flags & (ENTITY_NON_LIVING | ENTITY_NO_PHYSICS) == 0
        && target.type_id() != "minecraft:armor_stand"
        && (flags & ENTITY_IS_PLAYER == 0
            || mobs::require().is_ok_and(|mobs| mobs.game_mode(target) == Some(0)))
}

pub(crate) fn freeze_direct(target: Entity<'_>, paid_owner: bool) {
    if paid_owner && ordinary_living(target) {
        // Both the burst and accepted direct hit set the released absolute dose.
        target.set_ticks_frozen(FULL_FREEZE_TICKS + FREEZE_TICKS);
    } else {
        freeze(target);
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

#[derive(Clone, Copy)]
enum Wave<'a> {
    LegacySpear,
    PaidSpear(Entity<'a>),
    Soda,
}

fn spear_center([x, y, z]: [f64; 3]) -> [f64; 3] {
    // The registered spear is 0.5 high; release uses getY(0.5).
    [x, y + 0.25, z]
}

pub(crate) fn explode(
    world: World<'_>,
    spear: Entity<'_>,
    owner: Option<i32>,
    from: [f64; 3],
) {
    let [x, y, z] = from;
    let legacy_center = [x, y + 0.5, z];
    let paid = owner.is_some_and(|id| {
        entities::require().is_ok_and(|actors| {
            actors.with_entity(world, id, |player| {
                if !ordinary_owner(player) {
                    return false;
                }
                if let Ok(fx) = effects::require() {
                    fx.emit_game_event(
                        world,
                        "minecraft:explode",
                        spear_center(from),
                        Some(player.id()),
                    );
                }
                wave(
                    world,
                    Some(spear.id()),
                    legacy_center,
                    DIAMETER,
                    Wave::PaidSpear(player),
                );
                true
            }) == Some(true)
        })
    });
    if !paid {
        if let Ok(fx) = effects::require() {
            fx.emit_game_event(world, "minecraft:explode", legacy_center, Some(spear.id()));
        }
        wave(world, Some(spear.id()), legacy_center, DIAMETER, Wave::LegacySpear);
    }
}

pub(crate) fn soda_burst(world: World<'_>, source: Option<i32>, center: [f64; 3]) {
    let Ok(native) = effects::require_world_explosion() else {
        return;
    };
    wave(world, source, center, f64::from(SODA_POWER) * 2., Wave::Soda);
    native.fluid_transparent_terrain(world, center, SODA_POWER, TERRAIN_STOP);
}

fn wave(world: World<'_>, source: Option<i32>, center: [f64; 3], diameter: f64, mode: Wave<'_>) {
    let (Ok(entities), Ok(mobs), Ok(contact), Ok(fx)) = (
        entities::require(),
        mobs::require(),
        projectile_world::require_actor_contact(),
        effects::require(),
    ) else {
        return;
    };
    fx.particles(world, "minecraft:snowflake", center, [0.34; 3], 0.13, 18);
    // Keep the old nonliving path and its geometry. The selected ordinary living
    // path uses the released half-height center and actual owning player.
    let [x, y, z] = center;
    let paid_center = [x, y - 0.25, z];
    let low = if matches!(mode, Wave::PaidSpear(_)) {
        paid_center
    } else {
        center
    };
    let min = low.map(|v| (v - diameter - 1.).floor());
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
            let payer = match mode {
                Wave::PaidSpear(player) => {
                    if target.id() == player.id() {
                        return;
                    }
                    ordinary_living(target).then_some(player)
                }
                _ => None,
            };
            let center = if payer.is_some() { paid_center } else { center };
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
            if let Some(player) = payer {
                // The released owner is the direct and indirect source. Include
                // the one-point zero-exposure minimum, but never injure an item.
                mobs.hurt_from(
                    target,
                    player,
                    player,
                    "minecraft:player_explosion",
                    damage(strength, diameter),
                );
            } else if matches!(mode, Wave::Soda) {
                target.hurt("minecraft:explosion", damage(strength, diameter));
            }
            let living = view.kind & (ENTITY_PLAYER | ENTITY_LIVING) != 0;
            let knockback = if living {
                blast_knockback(target, strength)
            } else {
                strength
            };
            let motion = if payer.is_some() {
                // The release adds the blast push to actual post-hurt motion.
                let Some(after) = target.view() else {
                    return;
                };
                after.motion
            } else {
                view.motion
            };
            let motion = std::array::from_fn(|i| motion[i] + shifted[i] / length * knockback);
            target.change(&EntityChange {
                mask: SET_MOTION,
                motion,
                ..Default::default()
            });
            if living {
                // In the release this still runs when exposure is zero or
                // the native injury is rejected during a prior hit cooldown.
                freeze_direct(target, payer.is_some());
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
        assert_eq!(damage(0., 4.), 1.);
        assert_eq!(damage(0.5, 4.), 11.);
        assert_eq!(damage(1., 4.), 29.);
        assert_eq!(spear_center([1., 2., 3.]), [1., 2.25, 3.]);
        assert_eq!(FULL_FREEZE_TICKS + FREEZE_TICKS, 340);
    }
}
