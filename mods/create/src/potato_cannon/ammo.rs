//! Select and debit the same stack as ProjectileWeaponItem and Player.getProjectile.

use std::sync::Arc;

use fastnbt::Value;
use moddedmc_api::{entities::Entity, services::create_potato_cannon};

use crate::{
    belt_inventory::{count, with_count},
    processing_recipes::item_id,
};

use super::{projectile_type::ProjectileType, projectile_types};

const OFFHAND: u32 = 40;

pub(super) struct Ammo {
    pub slot: u32,
    pub type_id: String,
    pub projectile_type: Arc<ProjectileType>,
    pub original: Vec<u8>,
    pub replacement: Vec<u8>,
    pub item: Value,
}

pub(super) fn select(player: Entity<'_>, main_slot: u32) -> Option<Ammo> {
    std::iter::once(OFFHAND)
        .chain(std::iter::once(main_slot))
        .chain((0..OFFHAND).filter(|&slot| slot != main_slot))
        .find_map(|slot| {
            let original = player.player_inventory_stack(slot)?;
            let stack = fastnbt::from_bytes::<Value>(&original).ok()?;
            let count = count(&stack);
            if count < 1 {
                return None;
            }
            let (type_id, projectile_type) = projectile_types::for_item(item_id(&stack)?)?;
            let (replacement, item) = if let Some(action) = projectile_type.add_on_action() {
                let [replacement, projectile] =
                    create_potato_cannon::for_action(action)?.prepare(&original)?;
                let item = fastnbt::from_bytes::<Value>(&projectile).ok()?;
                (replacement, item)
            } else {
                let replacement = if count > 1 {
                    fastnbt::to_bytes(&with_count(&stack, count - 1)).ok()?
                } else {
                    Vec::new()
                };
                (replacement, with_count(&stack, 1))
            };
            Some(Ammo {
                slot,
                type_id,
                projectile_type,
                original,
                replacement,
                item,
            })
        })
}

pub(super) fn recovery_chance(level: i32) -> f32 {
    if level > 0 {
        0.125 + level as f32 * 0.125
    } else {
        0.0
    }
}

pub(super) fn reload_ticks(base: i32, dual_wielding: bool) -> u32 {
    if base <= 0 {
        return 0;
    }
    if dual_wielding {
        (i64::from(base) * 2 / 3) as u32
    } else {
        base as u32
    }
}
