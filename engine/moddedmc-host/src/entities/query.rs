//! Entity flag classification and bounded box/player queries.

use std::sync::{PoisonError, atomic::Ordering};

use moddedmc_api::abi::{self, WorldRef};
use pumpkin_core::entity::{
    EntityBase, living::LivingEntity, mob::zombie::zombie_villager::ZombieVillagerEntity,
    player::Player,
};
use pumpkin_data::entity::EntityType;
use pumpkin_util::math::boundingbox::BoundingBox;

use crate::content::{entity, world};

use super::finite;

/// Vanilla `HangingEntity` subclasses.
const HANGING: [&EntityType; 3] = [
    &EntityType::PAINTING,
    &EntityType::ITEM_FRAME,
    &EntityType::GLOW_ITEM_FRAME,
];
/// Entities whose vanilla `getPistonPushReaction()` is always `IGNORE_ENTITY`.
const PUSH_IGNORED: [&EntityType; 7] = [
    &EntityType::AREA_EFFECT_CLOUD,
    &EntityType::BLOCK_DISPLAY,
    &EntityType::ITEM_DISPLAY,
    &EntityType::TEXT_DISPLAY,
    &EntityType::INTERACTION,
    &EntityType::MARKER,
    &EntityType::OMINOUS_ITEM_SPAWNER,
];
/// Common non-living entity types that never implement `LivingEntity`.
/// Used to skip upgrading `Weak` handles inside `EntityIndex` when `ENTITY_NON_LIVING` is excluded.
const NON_LIVING_FAST: [u16; 27] = [
    EntityType::ITEM.id,
    EntityType::EXPERIENCE_ORB.id,
    EntityType::ARROW.id,
    EntityType::SPECTRAL_ARROW.id,
    EntityType::TRIDENT.id,
    EntityType::FALLING_BLOCK.id,
    EntityType::TNT.id,
    EntityType::FIREBALL.id,
    EntityType::SMALL_FIREBALL.id,
    EntityType::DRAGON_FIREBALL.id,
    EntityType::SNOWBALL.id,
    EntityType::EGG.id,
    EntityType::ENDER_PEARL.id,
    EntityType::EYE_OF_ENDER.id,
    EntityType::FIREWORK_ROCKET.id,
    EntityType::LIGHTNING_BOLT.id,
    EntityType::EXPERIENCE_BOTTLE.id,
    EntityType::SPLASH_POTION.id,
    EntityType::LINGERING_POTION.id,
    EntityType::LLAMA_SPIT.id,
    EntityType::SHULKER_BULLET.id,
    EntityType::WITHER_SKULL.id,
    EntityType::FISHING_BOBBER.id,
    EntityType::LEASH_KNOT.id,
    EntityType::END_CRYSTAL.id,
    EntityType::EVOKER_FANGS.id,
    EntityType::WIND_CHARGE.id,
];

#[inline]
fn type_allowed_for_exclude(ty: &'static EntityType, exclude: u32) -> bool {
    if exclude & abi::ENTITY_HANGING != 0 && HANGING.contains(&ty) {
        return false;
    }
    if exclude & abi::ENTITY_PUSH_IGNORED != 0 && PUSH_IGNORED.contains(&ty) {
        return false;
    }
    if exclude & abi::ENTITY_NON_LIVING != 0
        && (NON_LIVING_FAST.contains(&ty.id) || HANGING.contains(&ty) || PUSH_IGNORED.contains(&ty))
    {
        return false;
    }
    true
}

pub unsafe extern "C" fn flags(raw: abi::EntityRef) -> u32 {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return 0;
    };
    flags_in(base, u32::MAX)
}

fn flags_in(base: &dyn EntityBase, mask: u32) -> u32 {
    collect_flags(base, mask, false)
}

/// `flags_in(base, mask) != 0` without evaluating the checks after the first match.
fn has_any_flag(base: &dyn EntityBase, mask: u32) -> bool {
    collect_flags(base, mask, true) != 0
}

fn collect_flags(base: &dyn EntityBase, mask: u32, first_only: bool) -> u32 {
    let mut flags = 0;
    macro_rules! check {
        ($flag:expr, $set:expr) => {
            if mask & $flag != 0 && $set {
                flags |= $flag;
                if first_only {
                    return flags;
                }
            }
        };
    }
    if mask == 0 {
        return 0;
    }
    let entity = base.get_entity();
    let alive = || {
        base.get_living_entity()
            .map_or_else(|| entity.is_alive(), LivingEntity::is_alive)
    };
    // Cheap type and atomic checks first; `ENTITY_NO_EQUIPMENT` takes a lock, so it is last.
    check!(abi::ENTITY_NON_LIVING, base.get_living_entity().is_none());
    check!(abi::ENTITY_IS_PLAYER, base.get_player().is_some());
    check!(abi::ENTITY_HANGING, HANGING.contains(&entity.entity_type));
    check!(
        abi::ENTITY_SNEAKING,
        entity.sneaking.load(Ordering::Relaxed)
    );
    check!(
        abi::ENTITY_NO_PHYSICS,
        entity.no_physics.load(Ordering::Relaxed)
    );
    check!(abi::ENTITY_PASSENGER, entity.get_vehicle().is_some());
    check!(
        abi::ENTITY_FLYING,
        base.get_player().is_some_and(Player::is_flying)
    );
    check!(abi::ENTITY_ALIVE, alive());
    let ordinary_living = || {
        base.get_player().is_none()
            && base.get_living_entity().is_some_and(LivingEntity::is_alive)
            && crate::mobs::registered_kind(base).is_none()
    };
    check!(
        abi::ENTITY_NONPLAYER_BURNING,
        entity.is_on_fire() && ordinary_living()
    );
    check!(
        abi::ENTITY_NONPLAYER_SPRINTING,
        entity.is_sprinting() && ordinary_living()
    );
    check!(
        abi::ENTITY_ZOMBIE_CURE_READY,
        entity.entity_type == &EntityType::ZOMBIE_VILLAGER
            && crate::mobs::registered_kind(base).is_none()
            && base
                .cast_any()
                .downcast_ref::<ZombieVillagerEntity>()
                .is_some_and(ZombieVillagerEntity::can_cure)
    );
    // ArmorStandEntity.can_hit is false only for a marker while the stand is alive.
    check!(
        abi::ENTITY_PUSH_IGNORED,
        (entity.entity_type == &EntityType::ARMOR_STAND && alive() && !base.can_hit())
            || PUSH_IGNORED.contains(&entity.entity_type)
    );
    check!(abi::ENTITY_IN_WATER, entity.is_in_water());
    check!(abi::ENTITY_ON_CLIMBABLE, base.on_climbable());
    check!(
        abi::ENTITY_BLOCKING,
        base.get_living_entity().is_some_and(|living| {
            living.item_use_time.load(Ordering::Relaxed) > 0 && living.is_blocking()
        })
    );
    check!(
        abi::ENTITY_AGGRESSIVE,
        base.get_mob()
            .is_some_and(|mob| mob.get_mob_entity().is_attacking())
    );
    check!(abi::ENTITY_PUSHABLE, base.is_pushable());
    if mask & (abi::ENTITY_NO_EQUIPMENT | abi::ENTITY_NO_MOD_EQUIPMENT) != 0
        && base.get_player().is_none()
        && let Some(living) = base.get_living_entity()
    {
        let equipment = living
            .entity_equipment
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if equipment.equipment.is_empty() {
            flags |= mask & (abi::ENTITY_NO_EQUIPMENT | abi::ENTITY_NO_MOD_EQUIPMENT);
        } else if mask & abi::ENTITY_NO_MOD_EQUIPMENT != 0
            && !equipment.equipment.values().any(|stack| {
                !stack.is_empty()
                    && stack.item.id >= pumpkin_data::item::Item::VANILLA_COUNT
                    && stack.item.registry_key.contains(':')
                    && !stack.item.registry_key.starts_with("minecraft:")
            })
        {
            flags |= abi::ENTITY_NO_MOD_EQUIPMENT;
        }
    }
    flags
}

pub unsafe extern "C" fn entities_in(
    raw: WorldRef,
    min: abi::Vec3,
    max: abi::Vec3,
    except: i32,
    out: *mut i32,
    capacity: usize,
) -> usize {
    // SAFETY: same borrowed world and output buffer, with no exclusions or skipped matches.
    unsafe { entities_matching(raw, min, max, except, 0, 0, out, capacity) }
}

pub unsafe extern "C" fn players(raw: WorldRef, out: *mut i32, capacity: usize) -> usize {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return 0;
    };
    let players = world.players.load();
    if !out.is_null() {
        for (index, player) in players.iter().take(capacity).enumerate() {
            // SAFETY: index is below the capacity of the caller's array.
            unsafe { out.add(index).write(player.entity_id()) };
        }
    }
    players.len()
}

pub unsafe extern "C" fn entities_matching(
    raw: WorldRef,
    min: abi::Vec3,
    max: abi::Vec3,
    except: i32,
    exclude: u32,
    skip: usize,
    out: *mut i32,
    capacity: usize,
) -> usize {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(min), Some(max)) = (unsafe { world(raw) }, finite(min), finite(max))
    else {
        return 0;
    };
    let aabb = BoundingBox::new(min, max);
    let mut seen = 0;
    let mut count = 0;
    let mut visit = |found: &dyn EntityBase| {
        let id = found.get_entity().entity_id;
        if id == except || (exclude != 0 && has_any_flag(found, exclude)) {
            return;
        }
        seen += 1;
        if seen <= skip {
            return;
        }
        if count < capacity && !out.is_null() {
            // SAFETY: count is below the capacity of the caller's array.
            unsafe { out.add(count).write(id) };
        }
        count += 1;
    };
    if min.x <= -30_000_000.0
        && min.y <= -30_000_000.0
        && min.z <= -30_000_000.0
        && max.x >= 30_000_000.0
        && max.y >= 30_000_000.0
        && max.z >= 30_000_000.0
    {
        let skip_non_living = exclude & abi::ENTITY_NON_LIVING != 0;
        world.entities.for_each_live(|found| {
            if skip_non_living && found.get_living_entity().is_none() {
                return;
            }
            if found.get_entity().bounding_box.load().intersects(&aabb) {
                pumpkin_core::world::entity_islands::check_reached(found.get_entity().entity_id);
                visit(found.as_ref());
            }
        });
    } else if exclude & (abi::ENTITY_HANGING | abi::ENTITY_PUSH_IGNORED | abi::ENTITY_NON_LIVING)
        != 0
    {
        world.visit_entities_of_type_at_box(
            &aabb,
            |ty| type_allowed_for_exclude(ty, exclude),
            |found| {
                visit(found.as_ref());
                std::ops::ControlFlow::Continue(())
            },
        );
    } else {
        world.visit_entities_at_box(&aabb, |found| {
            visit(found.as_ref());
            std::ops::ControlFlow::Continue(())
        });
    }
    if exclude & abi::ENTITY_IS_PLAYER == 0 {
        for player in world.players.load().iter() {
            if player.get_entity().bounding_box.load().intersects(&aabb) {
                pumpkin_core::world::entity_islands::check_reached(player.entity_id());
                visit(player.as_ref());
            }
        }
    }
    count
}
