//! Released Relicheirus Primordial Soup admission and loaded tree-push window.
mod launch;
mod tree;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, ENTITY_ALIVE, Entity},
    interaction::{UseMob, UseResult},
    mob_ai, mobs,
};

const SOUP: &str = "alexscaves:primordial_soup";
const ACTIVE_TICKS: i64 = 1_200;
pub(crate) use launch::publish_ready;
pub(super) use launch::register;
pub(crate) use tree::{FALLING_TREE, TreeFactory, actor_event, register_kind};

type Key = (&'static str, [u8; 16]);
static FED: LazyLock<Mutex<HashMap<Key, Window>>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy)]
struct Window {
    left: i64,
    tick: i64,
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_extension(WorldExtension::GameTime)?;
    content.require_extension(WorldExtension::Dimension)?;
    effects::require()?.require_item_stack_particles()?;
    tree::require()
}

fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((world.dimension_id()?, mobs::require().ok()?.uuid(mob)?))
}

fn loaded_remaining(window: Window, now: i64) -> i64 {
    match now - window.tick {
        0 => window.left,
        1 => window.left.saturating_sub(1),
        // Original synchronized countdown is not written to entity NBT.
        // Once unloaded, a reactivated actor has no paid push window.
        _ => 0,
    }
}

fn active(world: World<'_>, mob: Entity<'_>) -> bool {
    key(world, mob)
        .zip(world.game_time())
        .is_some_and(|(key, now)| {
            FED.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&key)
                .is_some_and(|window| loaded_remaining(*window, now) > 0)
        })
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return;
    };
    let mut fed = FED.lock().unwrap_or_else(PoisonError::into_inner);
    if now.rem_euclid(128) == 0 {
        fed.retain(|&(dimension, _), window| {
            dimension != key.0 || loaded_remaining(*window, now) > 0
        });
    }
    if let Some(window) = fed.get_mut(&key) {
        window.left = loaded_remaining(*window, now);
        window.tick = now;
        if window.left == 0 {
            fed.remove(&key);
        }
    }
}

#[derive(serde::Deserialize)]
struct Held {
    id: String,
    count: i32,
}

pub(crate) fn meal(ctx: &mut UseMob<'_>) -> Option<UseResult> {
    let original = ctx.stack.read()?;
    let held: Held = fastnbt::from_bytes(&original).ok()?;
    if held.id != SOUP {
        return None;
    }
    if held.count != 1 {
        return Some(UseResult::Fail);
    }

    let result = (|| {
        let (mob, player) = (ctx.mob?, ctx.player?);
        if mob.flags() & ENTITY_ALIVE == 0 {
            return Some(UseResult::Pass);
        }
        let active_target = mob_ai::require().ok()?.target(mob);
        let entities = entities::require().ok()?;
        let mobs = mobs::require().ok()?;
        if active_target.is_some_and(|id| {
            entities.with_entity(ctx.world, id, |target| {
                target.id() == player.id() || mobs.allied(target, player)
            }) == Some(true)
        }) {
            return Some(UseResult::Pass);
        }
        let key = key(ctx.world, mob)?;
        let now = ctx.world.game_time()?;
        {
            let mut fed = FED.lock().unwrap_or_else(PoisonError::into_inner);
            if fed
                .get(&key)
                .is_some_and(|row| loaded_remaining(*row, now) > 0)
            {
                return Some(UseResult::Pass);
            }
            if !ctx.creative {
                let bowl = fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": "minecraft:bowl", "count": 1_i32,
                }))
                .ok()?;
                if !ctx.stack.write(&bowl) {
                    return None;
                }
            }
            fed.insert(
                key,
                Window {
                    left: ACTIVE_TICKS,
                    tick: now,
                },
            );
        }

        // PrehistoricMixtureItem applies nutrition as healing. The released
        // Relicheirus-specific soup behavior replaces generic Haste.
        mobs.heal(mob, 6.0);
        crumbs(ctx.world, mob, &original);
        Some(UseResult::Success)
    })();
    Some(result.unwrap_or(UseResult::Fail))
}

fn crumbs(world: World<'_>, mob: Entity<'_>, stack: &[u8]) {
    let (Ok(fx), Some(body)) = (effects::require(), mob.body()) else {
        return;
    };
    let mut individual = 0;
    while individual < 4 + mob.combat_random_int(3).unwrap_or(0) {
        let mut at = [0.; 3];
        for (axis, result) in at.iter_mut().enumerate() {
            let spread = if axis == 1 { 1.0 } else { f64::from(0.8_f32) };
            let sample = f64::from(mob.combat_random_float().unwrap_or(0.5));
            let center = f64::midpoint(body.min[axis], body.max[axis]);
            *result = center + (sample - 0.5) * (body.max[axis] - body.min[axis]) * spread;
        }
        fx.item_stack_particles(world, stack, at, [0.; 3], 0.0, 1, None);
        individual += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_loaded_ticks_spend_the_1200_window_and_reactivation_does_not_restore_it() {
        let window = Window {
            left: ACTIVE_TICKS,
            tick: 50,
        };
        assert_eq!(loaded_remaining(window, 50), 1_200);
        assert_eq!(loaded_remaining(window, 51), 1_199);
        assert_eq!(loaded_remaining(window, 52), 0);
        assert_eq!(loaded_remaining(Window { left: 1, tick: 50 }, 51), 0);
    }
}
