//! The entity functions appended to `moddedmc:entities` v1: ids, lookup, movement, effects,
//! step height, box queries and mod data saved with the entity.

use std::{
    collections::{HashMap, VecDeque},
    ffi::c_void,
    io::Cursor,
    sync::{Arc, Mutex, PoisonError, atomic::Ordering},
};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::entity::{
    Entity, EntityBase, living::LivingEntity, mob::zombie::zombie_villager::ZombieVillagerEntity,
    player::Player, r#type::from_type,
};
use pumpkin_data::{
    attributes::Attributes, effect::StatusEffect, entity::EntityType, potion::Effect,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, deserializer::NbtReadHelperJava};
use pumpkin_protocol::{
    java::{client::play::CCustomPayload, server::play::SPlayerInput},
    ser::NetworkWriteExt,
};
use pumpkin_util::math::{boundingbox::BoundingBox, position::BlockPos, vector3::Vector3};
use uuid::Uuid;

use crate::content::{entity, shared, world};

static ITEM_DESTROYED: crate::native::HookList<abi::ItemDestroyedFn> =
    crate::native::HookList::new();
static ITEM_LOSS: crate::native::HookList<abi::ItemLossFn> = crate::native::HookList::new();
static ITEM_EXPLOSION_IMMUNITY: crate::native::HookList<abi::ItemExplosionImmunityFn> =
    crate::native::HookList::new();

pub unsafe extern "C" fn player_permission_level(raw: abi::PlayerRef) -> i32 {
    // SAFETY: player is borrowed for this call.
    unsafe { crate::native::player(raw) }.map_or(-1, |player| player.permission_lvl.load() as i32)
}

pub unsafe extern "C" fn player_is_listed_operator(raw: abi::PlayerRef) -> i32 {
    // SAFETY: player is borrowed for this call.
    let Some(player) = (unsafe { crate::native::player(raw) }) else {
        return -1;
    };
    let Some(server) = player.world().server.upgrade() else {
        return -1;
    };
    server.data.operator_config.read().map_or(-1, |config| {
        i32::from(config.get_entry(&player.gameprofile.id).is_some())
    })
}

pub unsafe extern "C" fn player_has_named_permission(raw: abi::PlayerRef, name: Str) -> i32 {
    if !(1..=256).contains(&name.len) {
        return -1;
    }
    // SAFETY: player and name are borrowed for this call.
    let (Some(player), name) = (unsafe { crate::native::player(raw) }, unsafe { name.str() })
    else {
        return -1;
    };
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return -1;
    };
    let Some(live) = world
        .get_player_by_uuid(player.gameprofile.id)
        .filter(|live| std::ptr::eq(live.as_ref(), player))
    else {
        return -1;
    };
    i32::from(live.has_permission(&server, name))
}

pub unsafe extern "C" fn is_animal(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }.map_or(-1, |base| {
        i32::from(base.get_mob().is_some_and(|mob| mob.as_animal().is_some()))
    })
}

pub unsafe extern "C" fn is_enemy(raw: abi::EntityRef) -> i32 {
    use pumpkin_core::entity::ai::target_match::TargetMatch;
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }.map_or(-1, |base| {
        i32::from(TargetMatch::Enemy.matches(base.get_entity().entity_type))
    })
}

pub unsafe extern "C" fn is_equine(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .and_then(pumpkin_core::entity::mob::Mob::as_abstract_horse)
        .is_some()
}

pub unsafe extern "C" fn equine_control(raw: abi::EntityRef, disable_ai: bool, speed: f32) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(horse) = unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .and_then(pumpkin_core::entity::mob::Mob::as_abstract_horse)
    else {
        return false;
    };
    if speed != -1.0 && !(0.0..=4.0).contains(&speed) {
        return false;
    }
    let mob = horse.get_mob_entity();
    let _mutation = mob.living_entity.entity.checkpoint_mutation();
    mob.set_no_ai(disable_ai);
    if speed >= 0.0 {
        horse.set_eating(false);
        horse.clear_standing();
        mob.set_speed(speed);
    }
    true
}

pub unsafe extern "C" fn notify_arrow_hit(source: abi::EntityRef, target: abi::EntityRef) -> bool {
    use pumpkin_protocol::java::client::play::{CGameEvent, GameEvent};
    // SAFETY: both entities are borrowed for this call.
    let (Some(shooter), Some(target)) = (unsafe {
        (
            entity(source).and_then(EntityBase::get_player),
            entity(target).and_then(EntityBase::get_player),
        )
    }) else {
        return false;
    };
    if shooter.entity_id() == target.entity_id() || shooter.world().uuid != target.world().uuid {
        return false;
    }
    shooter.try_send_client_packet(&CGameEvent::new(GameEvent::ArrowHitPlayer, 0.0));
    true
}

pub unsafe extern "C" fn is_crouching(raw: abi::EntityRef) -> i32 {
    use pumpkin_data::entity::EntityPose;
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }.map_or(-1, |base| {
        i32::from(base.get_entity().pose.load() == EntityPose::Crouching)
    })
}

pub unsafe extern "C" fn world_random_int(raw: abi::EntityRef, bound: i32) -> i32 {
    // SAFETY: the entity is borrowed for this callback.
    unsafe { entity(raw) }
        .and_then(|entity| entity.get_entity().world.load().next_gameplay_int(bound))
        .unwrap_or(-1)
}

pub unsafe extern "C" fn set_pitch(raw: abi::EntityRef, pitch: f32) -> bool {
    // SAFETY: entity is borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| base.get_mob().is_some()) else {
        return false;
    };
    if !pitch.is_finite() {
        return false;
    }
    base.get_entity().set_pitch(pitch);
    true
}

pub unsafe extern "C" fn air_supply(raw: abi::EntityRef, out: *mut i32) -> bool {
    // SAFETY: entity and output are borrowed for the call.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    if let Some(player) = base.get_player() {
        *out = player.breath_manager.air_supply.load(Ordering::Relaxed);
    } else if let Some(living) = base.get_living_entity() {
        *out = living.entity.air_supply.load(Ordering::Relaxed);
    } else {
        return false;
    }
    true
}

pub unsafe extern "C" fn set_air_supply(raw: abi::EntityRef, air: i32) -> bool {
    // SAFETY: entity is borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if let Some(player) = base.get_player() {
        player
            .breath_manager
            .air_supply
            .store(air.clamp(0, 300), Ordering::Relaxed);
        player.breath_manager.send_air_supply(player);
    } else if let Some(living) = base.get_living_entity() {
        living.entity.set_air_supply(air);
    } else {
        return false;
    }
    true
}

pub unsafe extern "C" fn navigation_state(
    raw: abi::EntityRef,
    out: *mut abi::NavigationState,
) -> bool {
    // SAFETY: entity and output are borrowed for this call.
    let (Some(mob), Some(out)) = (
        (unsafe { entity(raw) }).and_then(EntityBase::get_mob),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    let steered = mob.get_mob_entity().steered();
    let nav = steered.navigator();
    let path = nav.get_path();
    *out = abi::NavigationState {
        done: nav.is_done(),
        path_found: path.is_some(),
        can_reach: path.is_some_and(pumpkin_core::entity::ai::pathfinder::path::Path::can_reach),
        stuck: nav.is_stuck(),
        idle: nav.is_idle(),
    };
    true
}

pub unsafe extern "C" fn on_item_destroyed(reg: abi::Reg, callback: abi::ItemDestroyedFn) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.item_destroyed.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.item_destroyed = Some(callback);
    abi::code::OK
}

pub fn register_item_destroyed(callback: Option<abi::ItemDestroyedFn>) {
    if let Some(callback) = callback {
        ITEM_DESTROYED.push(callback);
    }
}

pub unsafe extern "C" fn on_item_loss(reg: abi::Reg, callback: abi::ItemLossFn) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.item_loss.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.item_loss = Some(callback);
    abi::code::OK
}

pub fn register_item_loss(callback: Option<abi::ItemLossFn>) {
    if let Some(callback) = callback {
        ITEM_LOSS.push(callback);
    }
}

pub fn item_loss(
    world: &Arc<pumpkin_core::world::World>,
    stack: &pumpkin_data::item_stack::ItemStack,
    cause: pumpkin_core::entity::item::ItemLossCause,
) -> bool {
    use pumpkin_core::entity::item::ItemLossCause;
    let Some(callbacks) = ITEM_LOSS.snapshot() else {
        return false;
    };
    let Some(saved) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    let cause = match cause {
        ItemLossCause::Damage(damage) => {
            let Some(server) = world.server.upgrade() else {
                return false;
            };
            crate::mob_ai::damage_type_name(&server, &damage)
        }
        ItemLossCause::Despawn => "despawn".to_owned(),
        ItemLossCause::Void => "void".to_owned(),
    };
    callbacks.iter().copied().any(|callback| {
        // SAFETY: world and saved stack/cause bytes live through the callback.
        unsafe {
            callback(
                Arc::as_ptr(world).cast(),
                Str::new(&bytes),
                Str::new(cause.as_bytes()),
            )
        }
    })
}

pub unsafe extern "C" fn on_item_explosion_immunity(
    reg: abi::Reg,
    callback: abi::ItemExplosionImmunityFn,
) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.item_explosion_immunity.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    staging.item_explosion_immunity = Some(callback);
    abi::code::OK
}

pub fn register_item_explosion_immunity(callback: Option<abi::ItemExplosionImmunityFn>) {
    if let Some(callback) = callback {
        ITEM_EXPLOSION_IMMUNITY.push(callback);
    }
}

pub fn item_explosion_immunity(
    world: &Arc<pumpkin_core::world::World>,
    stack: &pumpkin_data::item_stack::ItemStack,
) -> bool {
    let Some(callbacks) = ITEM_EXPLOSION_IMMUNITY.snapshot() else {
        return false;
    };
    let Some(saved) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    callbacks.iter().copied().any(|callback| {
        // SAFETY: world and saved stack bytes live through the callback.
        unsafe { callback(Arc::as_ptr(world).cast(), Str::new(&bytes)) }
    })
}

pub fn item_destroyed(
    world: &Arc<pumpkin_core::world::World>,
    stack: &pumpkin_data::item_stack::ItemStack,
    damage: Option<pumpkin_data::damage::DamageType>,
) {
    let Some(callbacks) = ITEM_DESTROYED.snapshot() else {
        return;
    };
    let Some(saved) = stack.to_nbt() else { return };
    let bytes = Nbt::from(saved).write_canonical();
    let cause = match damage {
        Some(damage) => {
            let Some(server) = world.server.upgrade() else {
                return;
            };
            crate::mob_ai::damage_type_name(&server, &damage)
        }
        None => "despawn".to_owned(),
    };
    for &callback in callbacks.iter() {
        // SAFETY: world and saved stack/cause bytes remain live until the callback returns.
        unsafe {
            callback(
                Arc::as_ptr(world).cast(),
                Str::new(&bytes),
                Str::new(cause.as_bytes()),
            );
        }
    }
}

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
/// Hops `has_indirect_passenger` follows before giving up on a malformed ride chain.
const MAX_RIDE_DEPTH: usize = 64;

fn finite(abi::Vec3([x, y, z]): abi::Vec3) -> Option<Vector3<f64>> {
    (x.is_finite() && y.is_finite() && z.is_finite()).then(|| Vector3::new(x, y, z))
}

pub unsafe extern "C" fn with_player_context(
    raw: abi::PlayerRef,
    context: *mut c_void,
    visit: unsafe extern "C" fn(*mut c_void, WorldRef, abi::EntityRef),
) -> bool {
    // SAFETY: the player handle was borrowed by the active mod callback.
    let Some(player) = (unsafe { crate::native::player(raw) }) else {
        return false;
    };
    let world = player.world();
    let player: &dyn EntityBase = player;
    // SAFETY: the world Arc, entity reference and caller's context outlive this synchronous visit.
    unsafe {
        visit(
            context,
            Arc::as_ptr(&world).cast(),
            (&raw const player).cast(),
        );
    };
    true
}

pub unsafe extern "C" fn as_player(raw: abi::EntityRef) -> abi::PlayerRef {
    // SAFETY: the source entity and the resulting player are borrowed for the callback.
    let player = unsafe { entity(raw) }.and_then(EntityBase::get_player);
    abi::PlayerRef(player.map_or(std::ptr::null(), |player| std::ptr::from_ref(player).cast()))
}

pub unsafe extern "C" fn has_scoreboard_tag(raw: abi::EntityRef, tag: Str) -> bool {
    // SAFETY: the entity and the tag are borrowed for this call.
    let (Some(base), tag) = (unsafe { entity(raw) }, unsafe { tag.str() }) else {
        return false;
    };
    base.get_entity().has_scoreboard_tag(tag)
}

pub unsafe extern "C" fn id(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is live for the callback.
    unsafe { entity(raw) }.map_or(0, |base| base.get_entity().entity_id)
}

pub unsafe extern "C" fn age(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for the callback.
    unsafe { entity(raw) }.map_or(-1, |base| base.get_entity().tick_count_including_sleep())
}

pub unsafe extern "C" fn with_entity(
    raw: WorldRef,
    id: i32,
    ctx: *mut c_void,
    visit: unsafe extern "C" fn(ctx: *mut c_void, entity: abi::EntityRef),
) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(found) = (unsafe { world(raw) }).and_then(|world| world.get_entity_by_id(id)) else {
        return false;
    };
    let base: &dyn EntityBase = found.as_ref();
    // SAFETY: `base` outlives the call and the mod only uses it during `visit`.
    unsafe { visit(ctx, (&raw const base).cast_mut().cast()) };
    true
}

pub unsafe extern "C" fn with_entity_uuid(
    raw: WorldRef,
    uuid: *const [u8; 16],
    ctx: *mut c_void,
    visit: unsafe extern "C" fn(*mut c_void, WorldRef, abi::EntityRef),
) -> bool {
    // SAFETY: the world and UUID are borrowed for this call.
    let (Some(world), Some(uuid)) = (unsafe { world(raw) }, unsafe { uuid.as_ref() }) else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let uuid = Uuid::from_bytes(*uuid);
    for level in server.worlds.load().iter() {
        // Players live in a separate index from tracked world entities.
        let found = level
            .get_player_by_uuid(uuid)
            .map(|player| -> Arc<dyn EntityBase> { player })
            .or_else(|| level.get_entity_by_uuid(uuid));
        if let Some(found) = found
            && !found.get_entity().removed.load(Ordering::Acquire)
        {
            let base: &dyn EntityBase = found.as_ref();
            // SAFETY: level and found outlive the synchronous callback.
            unsafe { visit(ctx, Arc::as_ptr(level).cast(), (&raw const base).cast()) };
            return true;
        }
    }
    false
}

pub unsafe extern "C" fn hurt(raw: abi::EntityRef, damage_type: Str, amount: f32) -> bool {
    if !amount.is_finite() || amount < 0.0 || damage_type.len == 0 || damage_type.len > 256 {
        return false;
    }
    // SAFETY: the entity handle and damage key are borrowed for this call.
    let (Some(entity), Ok(key)) = (
        unsafe { entity(raw) },
        std::str::from_utf8(unsafe { damage_type.bytes() }),
    ) else {
        return false;
    };
    let Some(server) = entity.get_entity().world.load().server.upgrade() else {
        return false;
    };
    server
        .datapack_manager
        .get_damage_type(key)
        .or_else(|| {
            // Like the damage command, fall back to the generated vanilla registry.
            let name = key.strip_prefix("minecraft:").unwrap_or(key);
            pumpkin_data::damage::DamageType::from_name(name)
        })
        .is_some_and(|damage| entity.damage_with_context(entity, amount, damage, None, None, None))
}

pub unsafe extern "C" fn hurt_by(
    raw: abi::EntityRef,
    attacker: i32,
    damage_type: Str,
    amount: f32,
) -> bool {
    // SAFETY: the handles and key are lent by the same SDK action.
    unsafe { hurt_by_inner(raw, attacker, damage_type, amount, 0) }
}

pub unsafe extern "C" fn hurt_by_disabling_shield(
    raw: abi::EntityRef,
    attacker: i32,
    damage_type: Str,
    amount: f32,
    ticks: u32,
) -> bool {
    let Ok(ticks) = i32::try_from(ticks) else {
        return false;
    };
    if !(1..=1200).contains(&ticks) || amount <= 0.0 {
        return false;
    }
    // SAFETY: the handles and key are lent by the same SDK action.
    unsafe { hurt_by_inner(raw, attacker, damage_type, amount, ticks) }
}

unsafe fn hurt_by_inner(
    raw: abi::EntityRef,
    attacker: i32,
    damage_type: Str,
    amount: f32,
    shield_cooldown: i32,
) -> bool {
    if !amount.is_finite()
        || amount < 0.0
        || damage_type.ptr.is_null()
        || !(1..=256).contains(&damage_type.len)
    {
        return false;
    }
    // SAFETY: the entity and damage type are borrowed for this call.
    let (Some(target), Ok(key)) = (
        unsafe { entity(raw) },
        std::str::from_utf8(unsafe { damage_type.bytes() }),
    ) else {
        return false;
    };
    let world = target.get_entity().world.load();
    let (Some(attacker), Some(server)) = (world.get_entity_by_id(attacker), world.server.upgrade())
    else {
        return false;
    };
    server
        .datapack_manager
        .get_damage_type(key)
        .or_else(|| {
            let name = key.strip_prefix("minecraft:").unwrap_or(key);
            pumpkin_data::damage::DamageType::from_name(name)
        })
        .is_some_and(|damage| {
            let attacker = Some(attacker.as_ref());
            if shield_cooldown > 0
                && let Some(player) = target.get_player()
                && player
                    .living_entity
                    .would_block_damage(target, &damage, amount, None, attacker)
            {
                crate::equipment::disable_blocking_player(player, shield_cooldown);
            }
            target.damage_with_context(target, amount, damage, None, attacker, attacker)
        })
}

pub unsafe extern "C" fn remove_effect(raw: abi::EntityRef, effect: Str) -> bool {
    // SAFETY: the entity and effect are borrowed for this call.
    let (Some(base), name) = (unsafe { entity(raw) }, unsafe { effect.str() }) else {
        return false;
    };
    let Some(effect) = pumpkin_core::entity::effect::resolve_status_effect(name) else {
        return false;
    };
    base.get_player().map_or_else(
        || {
            base.get_living_entity()
                .is_some_and(|living| living.remove_effect(effect))
        },
        |player| player.remove_effect(effect),
    )
}

pub unsafe extern "C" fn broadcast_event(raw: abi::EntityRef, event: u8) -> bool {
    // SAFETY: the entity is borrowed for the current callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let entity = base.get_entity();
    let packet =
        pumpkin_protocol::java::client::play::CEntityStatus::new(entity.entity_id, event as i8);
    entity
        .world
        .load()
        .send_to_tracking_players_and_self(entity, &packet);
    true
}

pub unsafe extern "C" fn remove_all_effects(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the current callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if let Some(player) = base.get_player() {
        return player.remove_all_effects();
    }
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    let effects: Vec<_> = living
        .active_effects
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .keys()
        .copied()
        .collect();
    let mut removed = false;
    for effect in effects {
        removed |= living.remove_effect(effect);
    }
    removed
}

pub unsafe extern "C" fn set_custom_name(raw: abi::EntityRef, json: Str) -> bool {
    if json.len == 0 || json.len > 64 * 1024 {
        return false;
    }
    // SAFETY: the entity is borrowed for the current call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    // SAFETY: the text bytes are borrowed for the current call.
    let bytes = unsafe { json.bytes() };
    let Ok(name) = serde_json::from_slice::<pumpkin_util::text::TextComponent>(bytes) else {
        return false;
    };
    base.get_entity().set_custom_name(name);
    true
}

pub unsafe extern "C" fn display_name(raw: abi::EntityRef, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed for the current callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let name = if base.get_player().is_some() {
        base.get_display_name()
    } else {
        // Some native display-name overrides are for trading screens; preserve
        // the actual custom name before falling back to the native default.
        base.get_entity()
            .custom_name
            .load()
            .as_ref()
            .clone()
            .or_else(|| crate::mobs::death_name(base))
            .unwrap_or_else(|| base.get_display_name())
    }
    .get_text();
    // SAFETY: the sink and UTF-8 bytes are borrowed for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(name.as_bytes())) };
    true
}

pub unsafe extern "C" fn attribute_value(raw: abi::EntityRef, attribute: Str) -> f64 {
    use pumpkin_data::data_component_impl::combat::attribute_from_name;
    // SAFETY: the entity and attribute are borrowed for this call.
    let (Some(living), Some(attribute)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_living_entity),
        attribute_from_name(unsafe { attribute.str() }),
    ) else {
        return f64::NAN;
    };
    living.get_attribute_value(attribute)
}

pub unsafe extern "C" fn ticks_frozen(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }.map_or(-1, |base| base.get_entity().get_frozen_ticks())
}

pub unsafe extern "C" fn set_ticks_frozen(raw: abi::EntityRef, ticks: i32) -> bool {
    // SAFETY: the entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if ticks < 0 {
        return false;
    }
    base.get_entity().set_frozen_ticks(ticks);
    true
}

pub unsafe extern "C" fn spawn_projectile(
    raw: WorldRef,
    kind: Str,
    owner: i32,
    target: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> i32 {
    // SAFETY: same borrowed inputs as this entry point.
    unsafe { spawn_projectile_inner(raw, kind, owner, target, position, velocity, false) }
}

pub unsafe extern "C" fn spawn_controlled_projectile(
    raw: WorldRef,
    kind: Str,
    owner: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> i32 {
    if owner < 0 {
        return -1;
    }
    // SAFETY: same borrowed inputs as this entry point.
    unsafe { spawn_projectile_inner(raw, kind, owner, -1, position, velocity, true) }
}

pub unsafe extern "C" fn spawn_ownerless_controlled(
    raw: WorldRef,
    kind: Str,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> i32 {
    // SAFETY: same borrowed inputs as the owned entry point.
    unsafe { spawn_projectile_inner(raw, kind, -1, -1, position, velocity, true) }
}

fn read_native_arrow(raw: Str) -> Option<pumpkin_data::item_stack::ItemStack> {
    use pumpkin_core::item::items::projectile_weapon::ProjectileWeaponItem;
    let stack = crate::stacks::read_exact_stack(raw)?;
    (!stack.is_empty() && ProjectileWeaponItem::is_arrow(stack.item)).then_some(stack)
}

pub unsafe extern "C" fn native_arrow_ammo_kind(raw: Str) -> i32 {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    use pumpkin_data::item::Item;
    let Some(stack) = read_native_arrow(raw) else {
        return -1;
    };
    i32::from(
        ![Item::ARROW.id, Item::TIPPED_ARROW.id].contains(&stack.item.id)
            || ArrowEntity::get_effect_color(&stack) != -1,
    )
}

pub unsafe extern "C" fn spawn_native_arrow(
    raw: WorldRef,
    shooter: abi::EntityRef,
    shot: *const abi::NativeArrowShot,
) -> i32 {
    use pumpkin_core::entity::projectile::arrow::{ArrowEntity, ArrowPickup};
    // SAFETY: the world, shooter, descriptor and saved stacks are borrowed for this call.
    let (Some(world), Some(shooter), Some(shot)) =
        (unsafe { (world(raw).and_then(shared), entity(shooter), shot.as_ref()) })
    else {
        return -1;
    };
    let (Some(position), Some(velocity), Some(ammunition)) = (
        finite(shot.position),
        finite(shot.velocity),
        read_native_arrow(shot.ammunition),
    ) else {
        return -1;
    };
    let shooter = shooter.get_entity();
    if !shooter.is_alive()
        || !Arc::ptr_eq(&world, &shooter.world.load())
        || !(0.0..=64.0).contains(&shot.damage_multiplier)
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    let pickup = match shot.pickup {
        0 => ArrowPickup::Disallowed,
        1 => ArrowPickup::Allowed,
        2 => ArrowPickup::CreativeOnly,
        _ => return -1,
    };
    let ammunition = ammunition.copy_with_count(1);
    let carrier = Entity::new(
        world.clone(),
        position,
        ArrowEntity::entity_type_for_item(ammunition.item),
    );
    let arrow = if shot.weapon.len == 0 {
        ArrowEntity::new_with_item(carrier, Some(shooter), &ammunition, pickup)
    } else {
        let Some(weapon) = crate::stacks::read_exact_stack(shot.weapon).filter(|s| !s.is_empty())
        else {
            return -1;
        };
        ArrowEntity::new_shot_with_weapon(carrier, shooter, &ammunition, &weapon, pickup)
    };
    let base = arrow.get_entity();
    base.set_rotation(
        velocity.x.atan2(velocity.z).to_degrees() as f32,
        velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
    );
    base.set_velocity(velocity);
    arrow.set_base_damage(arrow.get_base_damage() * shot.damage_multiplier);
    arrow.apply_on_projectile_spawned(&ammunition);
    let id = base.entity_id;
    if world.spawn_entity(Arc::new(arrow)) {
        id
    } else {
        -1
    }
}

pub unsafe extern "C" fn throw_native_splash(
    raw: WorldRef,
    shooter: abi::EntityRef,
    shot: *const abi::NativeSplashShot,
) -> i32 {
    use pumpkin_core::entity::projectile::splash_potion::SplashPotionEntity;
    use pumpkin_data::item::Item;

    // SAFETY: the world, shooter, descriptor and saved stack are borrowed for this call.
    let (Some(world), Some(shooter), Some(shot)) =
        (unsafe { (world(raw).and_then(shared), entity(shooter), shot.as_ref()) })
    else {
        return -1;
    };
    let (Some(position), Some(direction), Some(stack)) = (
        finite(shot.position),
        finite(shot.direction),
        crate::stacks::read_exact_stack(shot.stack),
    ) else {
        return -1;
    };
    let shooter = shooter.get_entity();
    if stack.item != &Item::SPLASH_POTION
        || stack.item_count != 1
        || !shooter.is_alive()
        || shooter.is_removed()
        || !Arc::ptr_eq(&world, &shooter.world.load())
        || (position - shooter.pos.load()).length_squared() > 16.0
        || !(f64::EPSILON..=1_048_576.0).contains(&direction.length_squared())
        || !(0.0 < shot.speed && shot.speed <= 16.0)
        || !(0.0..=32.0).contains(&shot.uncertainty)
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    let bottle = SplashPotionEntity::new_shot(
        Entity::new(world.clone(), position, &EntityType::SPLASH_POTION),
        shooter,
    );
    bottle.set_item_stack(stack);
    bottle.thrown.set_velocity(
        direction.x,
        direction.y,
        direction.z,
        shot.speed,
        shot.uncertainty,
    );
    let id = bottle.get_entity().entity_id;
    if world.spawn_entity(Arc::new(bottle)) {
        id
    } else {
        -1
    }
}

pub unsafe extern "C" fn spawn_controlled_arrow(
    raw: WorldRef,
    owner: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
    ammunition: Str,
    weapon: Str,
) -> i32 {
    use pumpkin_core::entity::projectile::arrow::{ArrowEntity, ArrowPickup, custom_arrow_ammo};
    use pumpkin_data::{item::Item, item_stack::ItemStack};

    // SAFETY: the world and stack images are borrowed for the call.
    let (Some(world), Some(position), Some(velocity)) = (
        unsafe { world(raw) }.and_then(shared),
        finite(position),
        finite(velocity),
    ) else {
        return -1;
    };
    let owner_entity = world.get_entity_by_id(owner);
    if (owner != -1 && owner_entity.is_none())
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    if (ammunition.len != 0 && ammunition.ptr.is_null())
        || (weapon.len != 0 && weapon.ptr.is_null())
    {
        return -1;
    }
    let ammunition = if ammunition.len == 0 {
        ItemStack::new(1, &Item::ARROW)
    } else {
        let Some(stack) = crate::stacks::read_stack(ammunition) else {
            return -1;
        };
        if stack.is_empty()
            || !([
                Item::ARROW.id,
                Item::SPECTRAL_ARROW.id,
                Item::TIPPED_ARROW.id,
            ]
            .contains(&stack.item.id)
                || custom_arrow_ammo(stack.item).is_some())
        {
            return -1;
        }
        stack.copy_with_count(1)
    };
    let weapon = if weapon.len == 0 {
        None
    } else {
        let Some(stack) = crate::stacks::read_stack(weapon).filter(|stack| !stack.is_empty())
        else {
            return -1;
        };
        Some(stack.copy_with_count(1))
    };
    let arrow = ArrowEntity::new_with_item(
        Entity::new(
            world.clone(),
            position,
            ArrowEntity::entity_type_for_item(ammunition.item),
        ),
        owner_entity.as_deref().map(EntityBase::get_entity),
        &ammunition,
        ArrowPickup::Disallowed,
    );
    *arrow.weapon.write().unwrap_or_else(PoisonError::into_inner) = weapon;
    arrow.entity.set_velocity(velocity);
    arrow.entity.set_rotation(
        velocity.x.atan2(velocity.z).to_degrees() as f32,
        velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
    );
    arrow
        .entity
        .controlled_projectile_lease
        .store(3, Ordering::Relaxed);
    arrow.entity.set_has_no_gravity(true);
    let id = arrow.entity.entity_id;
    if world.spawn_entity(Arc::new(arrow)) {
        id
    } else {
        -1
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "Keep projectile validation and spawning together."
)]
unsafe fn spawn_projectile_inner(
    raw: WorldRef,
    kind: Str,
    owner: i32,
    target: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
    controlled: bool,
) -> i32 {
    use pumpkin_core::entity::{
        mob::shulker::Axis,
        projectile::{
            arrow::{ArrowEntity, ArrowPickup, custom_arrow_ammo},
            shulker_bullet::ShulkerBulletEntity,
        },
    };
    // SAFETY: the world and kind are borrowed for this call.
    let (Some(world), Some(position), Some(velocity)) = (
        unsafe { world(raw) }.and_then(shared),
        finite(position),
        finite(velocity),
    ) else {
        return -1;
    };
    // SAFETY: the projectile kind is borrowed for this call.
    let name = unsafe { kind.str() };
    let ammo = (!controlled)
        .then(|| pumpkin_data::item::Item::from_registry_key(name))
        .flatten()
        .filter(|item| custom_arrow_ammo(item).is_some());
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    if controlled && !matches!(name, "fireball" | "snowball" | "arrow" | "spectral_arrow") {
        return -1;
    }
    if ammo.is_none()
        && !matches!(
            name,
            "arrow"
                | "spectral_arrow"
                | "trident"
                | "fireball"
                | "small_fireball"
                | "dragon_fireball"
                | "wither_skull"
                | "shulker_bullet"
                | "snowball"
                | "egg"
                | "ender_pearl"
                | "experience_bottle"
                | "llama_spit"
                | "wind_charge"
                | "breeze_wind_charge"
        )
    {
        return -1;
    }
    let Some(kind) = ammo
        .map(|_| &EntityType::ARROW)
        .or_else(|| EntityType::from_name(name))
    else {
        return -1;
    };
    let owner_entity = world.get_entity_by_id(owner);
    if owner_entity.is_none() && !(controlled && owner == -1) {
        return -1;
    }
    if world
        .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
        .is_none()
    {
        return -1;
    }
    let owner = owner_entity.as_deref().map(EntityBase::get_entity);
    let projectile: Arc<dyn EntityBase> = if let Some(item) = ammo {
        let arrow = ArrowEntity::new_with_item(
            Entity::new(world.clone(), position, &EntityType::ARROW),
            owner,
            &pumpkin_data::item_stack::ItemStack::new(1, item),
            ArrowPickup::Disallowed,
        );
        arrow.entity.set_rotation(
            velocity.x.atan2(velocity.z).to_degrees() as f32,
            velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
        );
        Arc::new(arrow)
    } else if kind == &EntityType::SHULKER_BULLET {
        let Some(owner) = owner else {
            return -1;
        };
        let Some(target) = world.get_entity_by_id(target) else {
            return -1;
        };
        let target = target.get_entity();
        let bullet = ShulkerBulletEntity::new(owner, target.entity_id, target.pos.load(), Axis::Y);
        bullet.entity.set_pos(position);
        Arc::new(bullet)
    } else {
        let projectile = from_type(kind, position, &world, Uuid::new_v4());
        let Some(reference) = projectile.get_projectile_owner() else {
            return -1;
        };
        reference.set_uuid(owner.map(|owner| owner.entity_uuid));
        projectile
    };
    projectile.get_entity().set_velocity(velocity);
    if controlled {
        let base = projectile.get_entity();
        base.controlled_projectile_lease.store(3, Ordering::Relaxed);
        base.set_has_no_gravity(true);
    }
    let id = projectile.get_entity().entity_id;
    if world.spawn_entity(projectile) {
        id
    } else {
        -1
    }
}

pub unsafe extern "C" fn step_controlled_projectile(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::Vec3,
) -> i32 {
    // SAFETY: the original ABI borrows the same inputs and does not request hit details.
    unsafe {
        step_controlled_projectile_hit(
            raw,
            velocity,
            context,
            filter,
            out,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    }
}

pub unsafe extern "C" fn step_controlled_projectile_hit(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::Vec3,
    target: *mut i32,
    part_multiplier: *mut f32,
) -> i32 {
    use pumpkin_core::entity::projectile::ProjectileHit;
    // SAFETY: projectile and output are borrowed for the call.
    let (Some(projectile), Some(velocity), false) =
        (unsafe { entity(raw) }, finite(velocity), out.is_null())
    else {
        return -1;
    };
    let Some((hit, _, position)) = controlled_projectile_trace(
        projectile,
        velocity,
        context,
        filter,
        ControlledTargets::Living,
        0.3,
        false,
    ) else {
        return -1;
    };
    // SAFETY: output checked above and borrowed for the call.
    unsafe { out.write(abi::Vec3([position.x, position.y, position.z])) };
    match hit {
        None => 0,
        Some(ProjectileHit::Block { .. }) => 1,
        Some(ProjectileHit::Entity {
            entity, multiplier, ..
        }) => {
            // SAFETY: optional outputs are supplied by the caller for this call.
            unsafe {
                if !target.is_null() {
                    target.write(entity.get_entity().entity_id);
                }
                if !part_multiplier.is_null() {
                    part_multiplier.write(multiplier);
                }
            }
            2
        }
    }
}

type ControlledTrace = (
    Option<pumpkin_core::entity::projectile::ProjectileHit>,
    Option<usize>,
    Vector3<f64>,
);

#[derive(Clone, Copy)]
enum ControlledTargets {
    Living,
    Physical,
    Pickable,
}

fn controlled_projectile_trace(
    projectile: &dyn EntityBase,
    velocity: Vector3<f64>,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    targets: ControlledTargets,
    margin: f64,
    block_impact: bool,
) -> Option<ControlledTrace> {
    use pumpkin_core::entity::projectile::{
        ProjectileHit, controlled_block_impact, trace_projectile_with_region,
    };
    use pumpkin_world::clip::ClipBlock;
    let base = projectile.get_entity();
    if base.is_removed()
        || base.controlled_projectile_lease.load(Ordering::Relaxed) < 0
        || velocity.length_squared() > 64.0 * 64.0
    {
        return None;
    }
    base.controlled_projectile_lease.store(3, Ordering::Relaxed);
    base.set_velocity(velocity);
    let (hit, region) = trace_projectile_with_region(
        projectile,
        |candidate| {
            let eligible = if matches!(targets, ControlledTargets::Pickable) {
                candidate.can_be_hit_by_projectile()
            } else {
                candidate
                    .get_living_entity()
                    .is_some_and(LivingEntity::is_alive)
            } || (!matches!(targets, ControlledTargets::Living)
                && crate::native_entity::damageable(candidate));
            // SAFETY: context and candidate are borrowed by the synchronous mod filter.
            eligible && unsafe { filter(context, (&raw const candidate).cast()) }
        },
        ClipBlock::Collider,
        margin,
        false,
    );
    let position = hit
        .as_ref()
        .map_or_else(|| base.pos.load() + velocity, ProjectileHit::hit_pos);
    if block_impact && let Some(hit) = hit.as_ref() {
        controlled_block_impact(projectile, hit);
    }
    if !base.is_removed() {
        base.set_pos(position);
    }
    Some((hit, region, position))
}

pub unsafe extern "C" fn step_controlled_projectile_contact(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    block_impact: bool,
    out: *mut abi::ControlledProjectileContact,
) -> i32 {
    // SAFETY: the filter, projectile and output are borrowed for this call.
    unsafe {
        step_controlled_projectile_with_options(
            raw,
            velocity,
            context,
            filter,
            out,
            None,
            block_impact,
        )
    }
}

pub unsafe extern "C" fn step_controlled_projectile_with_margin(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    margin: f64,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::ControlledProjectileContact,
) -> i32 {
    if !(0.0..=1.0).contains(&margin) {
        return -1;
    }
    // SAFETY: the filter, projectile and output are borrowed for this call.
    unsafe {
        step_controlled_projectile_with_options(
            raw,
            velocity,
            context,
            filter,
            out,
            Some(margin),
            false,
        )
    }
}

unsafe fn step_controlled_projectile_with_options(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::ControlledProjectileContact,
    margin: Option<f64>,
    block_impact: bool,
) -> i32 {
    use pumpkin_core::entity::projectile::ProjectileHit;
    // SAFETY: projectile and output are borrowed for this call.
    let (Some(projectile), Some(velocity), Some(out)) =
        (unsafe { entity(raw) }, finite(velocity), unsafe {
            out.as_mut()
        })
    else {
        return -1;
    };
    let targets = if margin.is_some() {
        ControlledTargets::Pickable
    } else {
        ControlledTargets::Physical
    };
    let Some((hit, region, position)) = controlled_projectile_trace(
        projectile,
        velocity,
        context,
        filter,
        targets,
        margin.unwrap_or(0.3),
        block_impact,
    ) else {
        return -1;
    };
    *out = abi::ControlledProjectileContact {
        position: abi::Vec3([position.x, position.y, position.z]),
        target: -1,
        region: -1,
        damage_multiplier: 1.0,
        block: abi::Pos::default(),
        world_border: false,
    };
    match hit {
        None => 0,
        Some(ProjectileHit::Block {
            pos, world_border, ..
        }) => {
            out.block = abi::Pos {
                x: pos.0.x,
                y: pos.0.y,
                z: pos.0.z,
            };
            out.world_border = world_border;
            1
        }
        Some(ProjectileHit::Entity {
            entity, multiplier, ..
        }) => {
            out.target = entity.get_entity().entity_id;
            out.region = region
                .and_then(|region| i32::try_from(region).ok())
                .unwrap_or(-1);
            out.damage_multiplier = multiplier;
            2
        }
    }
}

pub unsafe extern "C" fn previous_projectile_hit(
    raw: abi::EntityRef,
    from: abi::Vec3,
    to: abi::Vec3,
    stop: abi::Vec3,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    position: *mut abi::Vec3,
    region: *mut abi::MultipartRegion,
) -> i32 {
    use pumpkin_core::entity::projectile::trace_previous_entity_hit;
    // SAFETY: the projectile and outputs are borrowed by the active callback.
    let (Some(projectile), Some(from), Some(to), Some(stop), Some(position), Some(region)) = (
        unsafe { entity(raw) },
        finite(from),
        finite(to),
        finite(stop),
        unsafe { position.as_mut() },
        unsafe { region.as_mut() },
    ) else {
        return -1;
    };
    let base = projectile.get_entity();
    if base.is_removed()
        || base.controlled_projectile_lease.load(Ordering::Relaxed) < 0
        || (to - from).length_squared() > 64.0 * 64.0
    {
        return -1;
    }
    let Some(((target, hit, multiplier), bounds)) =
        trace_previous_entity_hit(base, from, to, stop, |candidate| {
            // SAFETY: context and candidate are borrowed by the synchronous mod filter.
            (candidate.can_be_hit_by_projectile() || crate::native_entity::damageable(candidate))
                && unsafe { filter(context, (&raw const candidate).cast()) }
        })
    else {
        return -1;
    };
    *position = abi::Vec3([hit.x, hit.y, hit.z]);
    *region = abi::MultipartRegion {
        min: [bounds.min.x, bounds.min.y, bounds.min.z],
        max: [bounds.max.x, bounds.max.y, bounds.max.z],
        damage_multiplier: multiplier,
    };
    target.get_entity().entity_id
}

pub unsafe extern "C" fn controlled_projectile_block_callback(
    raw: abi::EntityRef,
    position: abi::Pos,
) -> bool {
    // SAFETY: the carrier is borrowed for the synchronous call.
    let Some(projectile) = (unsafe { entity(raw) }) else {
        return false;
    };
    let carrier = projectile.get_entity();
    if !live_controlled_projectile(carrier) {
        return false;
    }
    let world = carrier.world.load_full();
    let position = crate::content::block_pos(position);
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    if !world.is_loaded(&position) {
        return false;
    }
    let (block, state) = world.get_block_and_state(&position);
    world.block_registry.on_projectile_hit(
        block,
        &world,
        projectile,
        &position,
        state,
        &carrier.pos.load(),
        &server,
    );
    true
}

pub unsafe extern "C" fn controlled_projectile_may_interact(
    raw: abi::EntityRef,
    position: abi::Pos,
) -> bool {
    // SAFETY: the carrier is borrowed for the synchronous call.
    let Some(projectile) = (unsafe { entity(raw) }) else {
        return false;
    };
    let carrier = projectile.get_entity();
    if !live_controlled_projectile(carrier) {
        return false;
    }
    let world = carrier.world.load();
    let position = crate::content::block_pos(position);
    world.is_loaded(&position)
        && pumpkin_core::entity::projectile::may_interact(projectile, &world, &position)
}

fn live_controlled_projectile(carrier: &Entity) -> bool {
    !carrier.is_removed() && carrier.controlled_projectile_lease.load(Ordering::Relaxed) > 0
}

pub static ARROW_RECOVERY: abi::ArrowRecoveryV1Impact = abi::ArrowRecoveryV1Impact {
    base: abi::ArrowRecoveryV1Damage {
        base: abi::ArrowRecoveryV1Typed {
            base: abi::ArrowRecoveryV1 {
                size: std::mem::size_of::<abi::ArrowRecoveryV1Impact>(),
                step_recoverable_arrow,
            },
            spawn_typed_arrow,
            apply_arrow_effects,
        },
        modify_arrow_damage,
    },
    hurt_arrow,
};

unsafe extern "C" fn hurt_arrow(
    raw: abi::EntityRef,
    direct: abi::EntityRef,
    causing: abi::EntityRef,
    amount: f32,
    fire_ticks: u32,
) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    if !amount.is_finite() || amount < 0.0 || fire_ticks > 12000 {
        return false;
    }
    // SAFETY: all three entity references are borrowed for the call.
    let (Some(target), Some(arrow), Some(shooter)) =
        (unsafe { entity(raw) }, unsafe { entity(direct) }, unsafe {
            entity(causing)
        })
    else {
        return false;
    };
    let carrier = target.get_entity();
    let world = carrier.world.load();
    if arrow.cast_any().downcast_ref::<ArrowEntity>().is_none()
        || !live_controlled_projectile(arrow.get_entity())
        || !Arc::ptr_eq(&world, &arrow.get_entity().world.load())
        || !Arc::ptr_eq(&world, &shooter.get_entity().world.load())
    {
        return false;
    }
    let previous = carrier.fire_ticks.load(Ordering::Relaxed);
    if fire_ticks != 0 {
        target.set_on_fire_for(fire_ticks as f32 / 20.0);
    }
    // SAFETY: the references and static damage key are valid for the synchronous call.
    let accepted = unsafe { hurt_from(raw, direct, causing, Str::from("minecraft:arrow"), amount) };
    if !accepted && fire_ticks != 0 {
        carrier.fire_ticks.store(previous, Ordering::Relaxed);
    }
    accepted
}

unsafe extern "C" fn modify_arrow_damage(
    raw: abi::EntityRef,
    victim: abi::EntityRef,
    base: f64,
) -> f64 {
    use pumpkin_core::{
        enchantment::helper::EnchantmentHelper, entity::projectile::arrow::ArrowEntity,
    };
    use pumpkin_data::enchantment::Enchantment;
    // SAFETY: the controlled arrow and victim are borrowed for this call.
    let (Some(arrow), Some(victim)) = (unsafe { entity(raw) }, unsafe { entity(victim) }) else {
        return f64::NAN;
    };
    let Some(arrow) = arrow.cast_any().downcast_ref::<ArrowEntity>() else {
        return f64::NAN;
    };
    if !base.is_finite()
        || arrow
            .entity
            .controlled_projectile_lease
            .load(Ordering::Relaxed)
            <= 0
        || !Arc::ptr_eq(
            &arrow.entity.world.load(),
            &victim.get_entity().world.load(),
        )
    {
        return f64::NAN;
    }
    let weapon = arrow
        .weapon
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(weapon) = weapon.as_ref() else {
        return base;
    };
    let mut damage = EnchantmentHelper::modify_damage_against(
        weapon,
        base,
        Some(victim.get_entity().entity_type),
    );
    let power = weapon.get_enchantment_level(&Enchantment::POWER);
    if power > 0 {
        Enchantment::POWER.modify_damage(power, &mut damage);
    }
    damage
}

unsafe extern "C" fn spawn_typed_arrow(
    raw: WorldRef,
    shooter: abi::EntityRef,
    position: abi::Vec3,
    velocity: abi::Vec3,
    ammunition: Str,
    weapon: Str,
) -> i32 {
    use pumpkin_core::entity::projectile::arrow::{ArrowEntity, ArrowPickup};
    use pumpkin_data::{item::Item, item_stack::ItemStack};
    // SAFETY: the world and shooter are borrowed for the synchronous launch.
    let (Some(world), Some(shooter), Some(position), Some(velocity)) = (
        unsafe { world(raw) }.and_then(shared),
        unsafe { entity(shooter) }.map(EntityBase::get_entity),
        finite(position),
        finite(velocity),
    ) else {
        return -1;
    };
    if !shooter.is_alive()
        || !Arc::ptr_eq(&world, &shooter.world.load())
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    let stack = if ammunition.len == 0 {
        ItemStack::new(1, &Item::ARROW)
    } else {
        let Some(stack) = crate::stacks::read_exact_stack(ammunition) else {
            return -1;
        };
        if stack.is_empty()
            || ![
                Item::ARROW.id,
                Item::TIPPED_ARROW.id,
                Item::SPECTRAL_ARROW.id,
            ]
            .contains(&stack.item.id)
        {
            return -1;
        }
        stack
    };
    let Some(weapon) = crate::stacks::read_exact_stack(weapon).filter(|stack| {
        !stack.is_empty() && [Item::BOW.id, Item::CROSSBOW.id].contains(&stack.item.id)
    }) else {
        return -1;
    };
    let arrow = ArrowEntity::new_with_item(
        Entity::new(
            world.clone(),
            position,
            ArrowEntity::entity_type_for_item(stack.item),
        ),
        Some(shooter),
        &stack,
        ArrowPickup::Disallowed,
    );
    let base = arrow.get_entity();
    base.set_rotation(
        velocity.x.atan2(velocity.z).to_degrees() as f32,
        velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
    );
    base.set_velocity(velocity);
    base.controlled_projectile_lease.store(3, Ordering::Relaxed);
    base.set_has_no_gravity(true);
    let id = base.entity_id;
    *arrow
        .weapon
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(weapon.copy_with_count(1));
    arrow.apply_on_projectile_spawned(&stack);
    if world.spawn_entity(Arc::new(arrow)) {
        id
    } else {
        -1
    }
}

unsafe extern "C" fn apply_arrow_effects(raw: abi::EntityRef, victim: abi::EntityRef) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    // SAFETY: both entity handles are borrowed for this effect callback.
    let (Some(arrow), Some(victim)) = (unsafe { (entity(raw), entity(victim)) }) else {
        return false;
    };
    let (Some(arrow), Some(living)) = (
        arrow.cast_any().downcast_ref::<ArrowEntity>(),
        victim.get_living_entity(),
    ) else {
        return false;
    };
    if arrow
        .entity
        .controlled_projectile_lease
        .load(Ordering::Relaxed)
        == 0
        || !living.entity.is_alive()
        || !Arc::ptr_eq(&arrow.entity.world.load(), &living.entity.world.load())
    {
        return false;
    }
    arrow.do_post_hurt_effects(living, victim);
    true
}

unsafe extern "C" fn step_recoverable_arrow(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    ammunition: Str,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::ControlledProjectileContact,
) -> i32 {
    use pumpkin_core::entity::projectile::{ProjectileHit, arrow::ArrowEntity};
    use pumpkin_data::{item::Item, item_stack::ItemStack};
    // SAFETY: the arrow and contact output are borrowed for the call.
    let (Some(arrow), Some(velocity), Some(out)) = (
        (unsafe { entity(raw) }).and_then(|base| base.cast_any().downcast_ref::<ArrowEntity>()),
        finite(velocity),
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    let Some((hit, region, position)) = controlled_projectile_trace(
        arrow,
        velocity,
        context,
        filter,
        ControlledTargets::Living,
        0.3,
        false,
    ) else {
        return -1;
    };
    *out = abi::ControlledProjectileContact {
        position: abi::Vec3([position.x, position.y, position.z]),
        target: -1,
        region: -1,
        damage_multiplier: 1.0,
        block: abi::Pos::default(),
        world_border: false,
    };
    match hit {
        None => 0,
        Some(ProjectileHit::Block {
            pos, world_border, ..
        }) => {
            out.block = crate::native::pos(pos);
            out.world_border = world_border;
            if world_border {
                return 1;
            }
            let stack = if ammunition.len == 0 {
                ItemStack::new(1, &Item::ARROW)
            } else {
                let Some(stack) = crate::stacks::read_exact_stack(ammunition) else {
                    return 1;
                };
                stack
            };
            if arrow.embed_controlled(pos, stack) {
                3
            } else {
                1
            }
        }
        Some(ProjectileHit::Entity {
            entity, multiplier, ..
        }) => {
            out.target = entity.get_entity().entity_id;
            out.region = region.and_then(|r| i32::try_from(r).ok()).unwrap_or(-1);
            out.damage_multiplier = multiplier;
            2
        }
    }
}

static PROJECTILE_IMPACT_CALLBACKS: crate::native::HookList<abi::ProjectileImpactFn> =
    crate::native::HookList::new();

pub unsafe extern "C" fn on_projectile_impact(
    reg: abi::Reg,
    callback: abi::ProjectileImpactFn,
) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }.projectile_impact;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

pub fn register_projectile_impact(callback: Option<abi::ProjectileImpactFn>) {
    let Some(callback) = callback else { return };
    if !PROJECTILE_IMPACT_CALLBACKS.push_if_installed(callback, || {
        pumpkin_core::entity::projectile::install_projectile_impact_hook(dispatch_projectile_impact)
    }) {
        tracing::error!("moddedmc: projectile impact hook already installed");
    }
}

// The borrowed raw projectile handle is a request token, not an entity lookup.
// No mod can select the affected actor, source, region, position, or damage amount.
struct ExactSnowballContact<T> {
    raw: abi::EntityRef,
    value: Option<T>,
}

impl<T> ExactSnowballContact<T> {
    fn take_for(&mut self, raw: abi::EntityRef) -> Option<T> {
        if raw.is_null() || raw != self.raw {
            return None;
        }
        self.value.take()
    }
}

struct ZeroThrownContact {
    world: Arc<pumpkin_core::world::World>,
    target: Arc<dyn EntityBase>,
    position: Vector3<f64>,
    region: Option<usize>,
}

thread_local! {
    static ZERO_THROWN_CONTACT: std::cell::RefCell<Option<ExactSnowballContact<ZeroThrownContact>>> =
        const { std::cell::RefCell::new(None) };
}

struct RestoreZeroThrownContact(Option<ExactSnowballContact<ZeroThrownContact>>);

impl Drop for RestoreZeroThrownContact {
    fn drop(&mut self) {
        ZERO_THROWN_CONTACT.replace(self.0.take());
    }
}

pub unsafe extern "C" fn consume_zero_thrown_snowball_contact(raw: abi::EntityRef) -> i32 {
    use pumpkin_data::damage::DamageType;

    // Match the exact live dispatch token before dereferencing the borrowed handle.
    // The once-only contact is moved out before invoking any native damage callbacks.
    let Some(contact) = ZERO_THROWN_CONTACT.with_borrow_mut(|scope| {
        scope.as_mut()?.take_for(raw)
    }) else {
        return -1;
    };
    // SAFETY: only the active synchronous dispatcher can lend this exact handle.
    let Some(projectile) = (unsafe { entity(raw) }) else {
        return -1;
    };
    let base = projectile.get_entity();
    if base.entity_type != &EntityType::SNOWBALL
        || base.is_removed()
        || !Arc::ptr_eq(&contact.world, &base.world.load())
    {
        return -1;
    }
    let Some(owner) = projectile.get_projectile_owner() else {
        return -1;
    };
    if contact.target.get_entity().is_removed()
        || !Arc::ptr_eq(&contact.world, &contact.target.get_entity().world.load())
    {
        // The admitted carrier still belongs to this world; no synthetic hit.
        let _ = contact.world.discard_entity(projectile);
        return -1;
    }

    // This is the same optional native owner resolution and region-aware damage
    // path used by SnowballEntity. The amount is deliberately exactly zero,
    // including a Blaze, and the direct source is still the live impact carrier.
    let owner = owner.get(&contact.world);
    let accepted = contact.target.damage_with_region(
        contact.target.as_ref(),
        0.0,
        DamageType::THROWN,
        Some(contact.position),
        Some(projectile),
        owner.as_deref(),
        contact.region,
    );
    if !Arc::ptr_eq(&contact.world, &base.world.load()) {
        return -1;
    }
    // An accepted or rejected hit can trigger native callbacks. Retire only the
    // original carrier; a prior removal during that hit is already terminal.
    if !contact.world.discard_entity(projectile) && !base.is_removed() {
        return -1;
    }
    i32::from(accepted)
}

#[cfg(test)]
#[test]
fn exact_snowball_impact_token_is_single_use() {
    let a = 1_u8;
    let b = 2_u8;
    let a = std::ptr::from_ref(&a).cast();
    let b = std::ptr::from_ref(&b).cast();
    let mut scope = ExactSnowballContact {
        raw: a,
        value: Some(17_u8),
    };
    assert_eq!(scope.take_for(std::ptr::null()), None);
    assert_eq!(scope.take_for(b), None);
    assert_eq!(scope.value, Some(17));
    assert_eq!(scope.take_for(a), Some(17));
    assert_eq!(scope.take_for(a), None);
}

fn dispatch_projectile_impact(
    projectile: &dyn EntityBase,
    hit: &pumpkin_core::entity::projectile::ProjectileHit,
) -> bool {
    use pumpkin_core::entity::projectile::ProjectileHit;
    let Some(callbacks) = PROJECTILE_IMPACT_CALLBACKS.snapshot() else {
        return false;
    };
    let world = projectile.get_entity().world.load();
    let (target, block, border) = match hit {
        ProjectileHit::Entity { entity, .. } => (Some(entity.as_ref()), None, false),
        ProjectileHit::Block {
            pos, world_border, ..
        } => (
            None,
            Some(abi::Pos {
                x: pos.0.x,
                y: pos.0.y,
                z: pos.0.z,
            }),
            *world_border,
        ),
    };
    let point = hit.hit_pos();
    let raw: abi::EntityRef = (&raw const projectile).cast();
    let zero_contact = match hit {
        ProjectileHit::Entity { entity, region, .. }
            if projectile.get_entity().entity_type == &EntityType::SNOWBALL =>
        {
            Some(ExactSnowballContact {
                raw,
                value: Some(ZeroThrownContact {
                    world: Arc::clone(&world),
                    target: Arc::clone(entity),
                    position: point,
                    region: *region,
                }),
            })
        }
        _ => None,
    };
    // Nested dispatch restores the enclosing request, including its consumed state.
    let _restore = RestoreZeroThrownContact(ZERO_THROWN_CONTACT.replace(zero_contact));
    let mut canceled = false;
    for &callback in callbacks.iter() {
        // SAFETY: all handles and the optional position live for the synchronous call.
        canceled |= unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                raw,
                target
                    .as_ref()
                    .map_or(std::ptr::null(), |t| std::ptr::from_ref(t).cast()),
                block.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                abi::Vec3([point.x, point.y, point.z]),
                border,
            )
        };
    }
    // Never run normal Snowball impact again after the claimed exact contact,
    // even when an opted-in callback returned false or cleanup was unavailable.
    canceled || ZERO_THROWN_CONTACT.with_borrow(|scope| {
        scope.as_ref().is_some_and(|scope| scope.value.is_none())
    })
}

pub unsafe extern "C" fn step_effect_projectile(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    margin: f64,
    block_first: bool,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::Vec3,
) -> i32 {
    use pumpkin_core::entity::projectile::ProjectileHit;
    // SAFETY: the actor, filter context and output are borrowed for the call.
    let (Some(projectile), Some(velocity), Some(out)) =
        (unsafe { entity(raw) }, finite(velocity), unsafe {
            out.as_mut()
        })
    else {
        return -1;
    };
    let Some((hit, position)) =
        trace_effect_projectile(projectile, velocity, margin, block_first, |candidate| {
            candidate.get_living_entity().is_some_and(LivingEntity::is_alive)
                // SAFETY: caller's filter context is borrowed synchronously.
                && unsafe { filter(context, (&raw const candidate).cast()) }
        })
    else {
        return -1;
    };
    *out = abi::Vec3([position.x, position.y, position.z]);
    match hit {
        None => 0,
        Some(ProjectileHit::Block { .. }) => 1,
        Some(ProjectileHit::Entity { .. }) => 2,
    }
}

pub unsafe extern "C" fn step_effect_projectile_contact(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    margin: f64,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::EffectProjectileContact,
) -> i32 {
    use pumpkin_core::entity::projectile::ProjectileHit;
    // SAFETY: the actor, filter context and output are borrowed for the call.
    let (Some(projectile), Some(velocity), Some(out)) =
        (unsafe { entity(raw) }, finite(velocity), unsafe {
            out.as_mut()
        })
    else {
        return -1;
    };
    let Some((hit, position)) =
        trace_effect_projectile(projectile, velocity, margin, false, |candidate| {
            !candidate.get_entity().is_removed()
                // SAFETY: caller's filter context is borrowed synchronously.
                && unsafe { filter(context, (&raw const candidate).cast()) }
        })
    else {
        return -1;
    };
    *out = abi::EffectProjectileContact {
        position: abi::Vec3([position.x, position.y, position.z]),
        target: -1,
        block: abi::Pos::default(),
        face: -1,
    };
    match hit {
        None => 0,
        Some(ProjectileHit::Block {
            pos,
            face,
            world_border,
            ..
        }) => {
            if !world_border {
                out.block = crate::native::pos(pos);
                out.face = i32::from(face.to_index());
            }
            1
        }
        Some(ProjectileHit::Entity { entity, .. }) => {
            out.target = entity.get_entity().entity_id;
            2
        }
    }
}

fn trace_effect_projectile(
    projectile: &dyn EntityBase,
    velocity: Vector3<f64>,
    margin: f64,
    block_first: bool,
    filter: impl Fn(&dyn EntityBase) -> bool,
) -> Option<(
    Option<pumpkin_core::entity::projectile::ProjectileHit>,
    Vector3<f64>,
)> {
    use pumpkin_core::entity::projectile::{ProjectileHit, trace_projectile_ordered};
    use pumpkin_world::clip::ClipBlock;

    let base = projectile.get_entity();
    if base.is_removed()
        || base.entity_type != &EntityType::INTERACTION
        || velocity.length_squared() > 64.0 * 64.0
        || !(0.0..=1.0).contains(&margin)
    {
        return None;
    }
    base.set_velocity(velocity);
    let hit =
        trace_projectile_ordered(projectile, filter, ClipBlock::Collider, margin, block_first);
    let position = hit
        .as_ref()
        .map_or_else(|| base.pos.load() + velocity, ProjectileHit::hit_pos);
    base.set_pos(position);
    Some((hit, position))
}

pub unsafe extern "C" fn hurt_from(
    raw: abi::EntityRef,
    direct: abi::EntityRef,
    causing: abi::EntityRef,
    damage_type: Str,
    amount: f32,
) -> bool {
    if !amount.is_finite() || amount < 0.0 || damage_type.len == 0 || damage_type.len > 256 {
        return false;
    }
    // SAFETY: all entities and the damage key are borrowed.
    let (Some(target), Some(direct), Some(causing), Ok(key)) = (
        unsafe { entity(raw) },
        unsafe { entity(direct) },
        unsafe { entity(causing) },
        std::str::from_utf8(unsafe { damage_type.bytes() }),
    ) else {
        return false;
    };
    let world = target.get_entity().world.load();
    if !Arc::ptr_eq(&world, &direct.get_entity().world.load())
        || !Arc::ptr_eq(&world, &causing.get_entity().world.load())
    {
        return false;
    }
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    server
        .datapack_manager
        .get_damage_type(key)
        .or_else(|| {
            pumpkin_data::damage::DamageType::from_name(
                key.strip_prefix("minecraft:").unwrap_or(key),
            )
        })
        .is_some_and(|damage| {
            target.damage_with_context(target, amount, damage, None, Some(direct), Some(causing))
        })
}

pub unsafe extern "C" fn perception_state(
    raw: abi::EntityRef,
    out: *mut abi::EntityPerceptionState,
) -> bool {
    // SAFETY: the entity and output are borrowed for this call.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let e = base.get_entity();

    *out = abi::EntityPerceptionState {
        invisible: e.invisible.load(Ordering::Relaxed),
        projectile: base.get_projectile_owner().is_some(),
        age: e.tick_count_including_sleep(),
        previous: native_previous_position(base),
    };
    true
}

pub unsafe extern "C" fn projectile_owner(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_owner_entity)
        .map_or(-1, |owner| owner.get_entity().entity_id)
}

pub unsafe extern "C" fn projectile_owner_uuid(raw: abi::EntityRef, out: *mut [u8; 16]) -> bool {
    // SAFETY: the entity and output are borrowed for this call.
    let (Some(owner), Some(out)) = (
        unsafe { entity(raw) }
            .and_then(EntityBase::get_projectile_owner)
            .and_then(|reference| reference.uuid()),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    *out = *owner.as_bytes();
    true
}

pub unsafe extern "C" fn is_projectile(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }.is_some_and(|base| base.get_projectile_owner().is_some())
}

pub unsafe extern "C" fn clean_grounded_arrows(raw: WorldRef, threshold: u32) -> usize {
    use pumpkin_core::entity::projectile::{
        arrow::{ArrowEntity, ArrowPickup},
        trident::TridentEntity,
    };
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return 0;
    };
    // Snapshot the loaded entities before discarding anything from the world.
    let entities = world.entities.load_full();
    let mut removed = 0;
    for entity in entities.iter() {
        let any = entity.cast_any();
        let state = any.downcast_ref::<ArrowEntity>().map_or_else(
            || {
                any.downcast_ref::<TridentEntity>()
                    .map(|trident| (trident.pickup.load(), &trident.flight))
            },
            |arrow| Some((arrow.pickup.load(), &arrow.flight)),
        );
        if state.is_some_and(|(pickup, flight)| {
            pickup == ArrowPickup::Disallowed
                && flight.is_in_ground()
                && flight.in_ground_time.load(Ordering::Relaxed) > threshold
        }) && world.discard_entity(entity.as_ref())
        {
            removed += 1;
        }
    }
    removed
}

pub unsafe extern "C" fn previous_position(raw: abi::EntityRef, out: *mut abi::Vec3) -> bool {
    // SAFETY: the entity is borrowed and the output is caller-owned.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    *out = abi::Vec3(native_previous_position(base));
    true
}

pub unsafe extern "C" fn previous_yaw(raw: abi::EntityRef, out: *mut f32) -> bool {
    // SAFETY: the entity is borrowed and the output is caller-owned.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    *out = base.get_entity().last_yaw.load();
    true
}

pub unsafe extern "C" fn set_mob_collision_disabled(raw: abi::EntityRef, disabled: bool) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| base.get_mob().is_some()) else {
        return false;
    };
    base.get_entity()
        .no_physics
        .store(disabled, Ordering::Relaxed);
    true
}

pub unsafe extern "C" fn combat_random_int(raw: abi::EntityRef, bound: i32) -> i32 {
    // SAFETY: the entity is borrowed for the active callback.
    unsafe { entity(raw) }
        .and_then(|base| base.get_entity().next_combat_int(bound))
        .unwrap_or(-1)
}

pub unsafe extern "C" fn combat_random_float(raw: abi::EntityRef) -> f32 {
    // SAFETY: the entity is borrowed for the active callback.
    unsafe { entity(raw) }.map_or(f32::NAN, |base| base.get_entity().next_combat_float())
}

pub unsafe extern "C" fn combat_random_gaussian(raw: abi::EntityRef) -> f64 {
    // SAFETY: the entity is borrowed for the active callback.
    unsafe { entity(raw) }.map_or(f64::NAN, |base| base.get_entity().next_combat_gaussian())
}

pub unsafe extern "C" fn dominant_arm(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return -1;
    };
    if let Some(player) = base.get_player() {
        return i32::from(player.config.load().main_hand == pumpkin_util::Hand::Right);
    }
    if let Some(mob) = base.get_mob() {
        return i32::from(!mob.get_mob_entity().is_left_handed());
    }
    base.get_living_entity().map_or(-1, |_| 1)
}

fn native_previous_position(base: &dyn EntityBase) -> [f64; 3] {
    let p = base.get_entity().last_pos.load();
    [p.x, p.y, p.z]
}

pub unsafe extern "C" fn is_simulated_player(raw: abi::EntityRef) -> bool {
    // SAFETY: the caller keeps the entity alive for this call.
    unsafe { crate::content::entity(raw) }
        .and_then(EntityBase::get_player)
        .is_some_and(|player| {
            matches!(
                player.client.as_ref(),
                pumpkin_core::net::ClientPlatform::SimulatedPlayer(_)
            )
        })
}

pub unsafe extern "C" fn is_attackable(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }.is_some_and(|base| {
        base.get_living_entity().is_some_and(LivingEntity::is_alive) && base.can_hit()
    })
}

pub unsafe extern "C" fn is_pickable(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }.is_some_and(|base| base.can_hit() && !base.is_spectator())
}

pub unsafe extern "C" fn can_freeze(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }.is_some_and(|base| base.get_entity().can_freeze(base))
}

pub unsafe extern "C" fn shulker_bullet_target(raw: abi::EntityRef) -> i32 {
    use pumpkin_core::entity::projectile::shulker_bullet::ShulkerBulletEntity;
    // SAFETY: the entity is borrowed for this call.
    let Some(bullet) = (unsafe { entity(raw) })
        .and_then(|base| base.cast_any().downcast_ref::<ShulkerBulletEntity>())
    else {
        return -1;
    };
    let target = bullet.target_id();
    if target >= 0
        && bullet
            .entity
            .world
            .load()
            .get_entity_by_id(target)
            .is_some()
    {
        target
    } else {
        -1
    }
}

fn inventory_stack(
    base: &dyn EntityBase,
    slot: u32,
) -> Option<pumpkin_data::item_stack::ItemStack> {
    use pumpkin_inventory::Inventory;
    if slot > 40 {
        return None;
    }
    let stack = base.get_player()?.inventory().get_stack(slot as usize);
    (!stack.is_empty()).then_some(stack)
}

pub unsafe fn emit_namespaced_key(key: &str, out: &abi::Sink) {
    const PREFIX: &[u8] = b"minecraft:";
    if key.contains(':') {
        // SAFETY: `key` lives for the duration of the synchronous sink call.
        unsafe { (out.put)(out.ctx, 0, Str::new(key.as_bytes())) };
        return;
    }
    let key_bytes = key.as_bytes();
    let total = PREFIX.len() + key_bytes.len();
    let mut stack_buf = [0u8; 128];
    if total <= stack_buf.len() {
        stack_buf[..PREFIX.len()].copy_from_slice(PREFIX);
        stack_buf[PREFIX.len()..total].copy_from_slice(key_bytes);
        // SAFETY: `stack_buf` lives until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(&stack_buf[..total])) };
    } else {
        let mut id = String::with_capacity(total);
        id.push_str("minecraft:");
        id.push_str(key);
        // SAFETY: `id` lives until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(id.as_bytes())) };
    }
}

#[inline]
fn namespaced_key_starts_with(key: &str, prefix: &str) -> bool {
    if key.contains(':') {
        return key.starts_with(prefix);
    }
    prefix.strip_prefix("minecraft:").map_or_else(
        || "minecraft:".starts_with(prefix),
        |rest| key.starts_with(rest),
    )
}

pub unsafe extern "C" fn fire_immune(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this synchronous, read-only query.
    let Some(base) = (unsafe { entity(raw) }) else {
        return -1;
    };
    let entity = base.get_entity();
    if entity.is_removed() {
        -1
    } else {
        i32::from(entity.is_fire_immune())
    }
}

pub unsafe extern "C" fn player_has_item_prefix(raw: abi::EntityRef, prefix: Str) -> bool {
    // SAFETY: the entity and prefix string are borrowed for this synchronous call.
    let (Some(player), prefix) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        unsafe { prefix.str() },
    ) else {
        return false;
    };
    let inv = player.inventory();
    {
        let guard = inv
            .main_inventory
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.iter().any(|stack| {
            !stack.is_empty() && namespaced_key_starts_with(stack.item.registry_key, prefix)
        }) {
            return true;
        }
    }
    let equipment = inv
        .entity_equipment
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    equipment.equipment.values().any(|stack| {
        !stack.is_empty() && namespaced_key_starts_with(stack.item.registry_key, prefix)
    })
}

pub unsafe extern "C" fn player_inventory_item(
    raw: abi::EntityRef,
    slot: u32,
    out: abi::Sink,
) -> bool {
    if slot > 40 {
        return false;
    }
    // SAFETY: the entity is borrowed for the active callback.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    let inv = player.inventory();
    let idx = slot as usize;
    let key: &'static str =
        if idx < pumpkin_inventory::player::player_inventory::PlayerInventory::MAIN_SIZE {
            let guard = inv
                .main_inventory
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let stack = &guard[idx];
            if stack.is_empty() {
                return false;
            }
            stack.item.registry_key
        } else {
            let Some(equip_slot) = inv.equipment_slots.get(&idx) else {
                return false;
            };
            let equipment = inv
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(stack) = equipment
                .equipment
                .get(equip_slot)
                .filter(|s| !s.is_empty())
            else {
                return false;
            };
            stack.item.registry_key
        };
    // SAFETY: `out` is a valid synchronous sink.
    unsafe { emit_namespaced_key(key, &out) };
    true
}

pub unsafe extern "C" fn player_inventory_stack(
    raw: abi::EntityRef,
    slot: u32,
    out: abi::Sink,
) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(saved) = (unsafe { entity(raw) })
        .and_then(|base| inventory_stack(base, slot))
        .and_then(|stack| stack.to_nbt())
    else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    // SAFETY: the bytes live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn player_fall_flying(raw: abi::EntityRef) -> bool {
    // SAFETY: borrowed entity for this call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_player)
        .is_some_and(|p| p.get_entity().is_fall_flying())
}

pub unsafe extern "C" fn set_player_fall_flying(raw: abi::EntityRef, flying: bool) -> bool {
    // SAFETY: borrowed entity for this call.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    crate::player_actions::set_glide(player.entity_id(), flying);
    if flying && !player.get_entity().is_fall_flying() {
        player.get_entity().set_fall_flying(true);
    } else if !flying && player.get_entity().is_fall_flying() {
        player.get_entity().stop_fall_flying();
    }
    true
}

pub unsafe extern "C" fn set_player_look(raw: abi::EntityRef, yaw: f32, pitch: f32) -> bool {
    use pumpkin_protocol::java::client::play::CPlayerRotation;
    use pumpkin_util::math::wrap_degrees;

    if !yaw.is_finite() || !(-90.0..=90.0).contains(&pitch) {
        return false;
    }
    // SAFETY: the player is borrowed for the synchronous call.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    let entity = player.get_entity();
    if entity.is_removed() || !entity.is_alive() {
        return false;
    }
    let yaw = wrap_degrees(yaw);
    let mutation = entity.checkpoint_mutation();
    entity.yaw.store(yaw);
    entity.pitch.store(pitch);
    drop(mutation);
    player.try_send_client_packet(&CPlayerRotation::new(yaw, pitch));
    true
}

pub unsafe extern "C" fn try_start_player_glide(raw: abi::EntityRef) -> bool {
    // SAFETY: the player is borrowed for the synchronous call.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    player.get_entity().is_alive()
        && !player.get_entity().is_removed()
        && player
            .world()
            .server
            .upgrade()
            .is_some_and(|server| player.try_to_start_fall_flying(&server))
}

pub unsafe extern "C" fn player_flight_boost(raw: abi::EntityRef, ticks: u32) -> bool {
    // SAFETY: borrowed entity for this call.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    crate::player_actions::flight_boost(player, ticks)
}

pub unsafe extern "C" fn player_selected_slot(raw: abi::EntityRef) -> i32 {
    // SAFETY: borrowed entity for this call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_player)
        .map_or(-1, |p| i32::from(p.inventory().get_selected_slot()))
}

pub unsafe extern "C" fn can_move_by(raw: abi::EntityRef, delta: abi::Vec3) -> bool {
    // SAFETY: entity is borrowed for this call.
    let (Some(base), Some(delta)) = (unsafe { entity(raw) }, finite(delta)) else {
        return false;
    };
    let e = base.get_entity();
    let world = e.world.load();
    let bounds = e.bounding_box.load().shift(delta);
    world.no_collision(base, bounds)
        && world
            .worldborder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .collision_shape_contains(&bounds)
}

pub unsafe extern "C" fn collision_box_clear(
    raw: abi::EntityRef,
    anchor: abi::Vec3,
    min: abi::Vec3,
    max: abi::Vec3,
) -> bool {
    // SAFETY: entity is borrowed for this call.
    let (Some(base), Some(anchor), Some(min), Some(max)) = (
        unsafe { entity(raw) },
        finite(anchor),
        finite(min),
        finite(max),
    ) else {
        return false;
    };
    if min.x >= max.x || min.y >= max.y || min.z >= max.z {
        return false;
    }
    let world = base.get_entity().world.load();
    if !world
        .level
        .is_chunk_loaded(&BlockPos::floored_v(anchor).chunk_position())
    {
        return false;
    }
    let bounds = BoundingBox::new(min, max);
    let inside_border = world
        .worldborder
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .collision_shape_contains(&bounds);
    inside_border && world.no_collision(base, bounds)
}

pub unsafe extern "C" fn player_stack_cooldown(raw: abi::EntityRef, slot: u32, ticks: i32) -> bool {
    // SAFETY: entity is borrowed for the synchronous call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let (Some(player), Some(stack)) = (base.get_player(), inventory_stack(base, slot)) else {
        return false;
    };
    let group = stack
        .get_use_cooldown()
        .and_then(|cooldown| cooldown.cooldown_group.clone())
        .unwrap_or_else(|| stack.item.registry_key.to_string());
    match ticks {
        -1 => !player.has_item_cooldown(&group),
        0.. => {
            player.set_item_cooldown(&group, ticks);
            true
        }
        _ => false,
    }
}

pub unsafe extern "C" fn player_item_cooldown(raw: abi::EntityRef, item: Str, ticks: u32) -> bool {
    // SAFETY: entity and item are borrowed for this call.
    let (Some(player), Ok(ticks)) = (
        (unsafe { entity(raw) }).and_then(EntityBase::get_player),
        i32::try_from(ticks),
    ) else {
        return false;
    };
    // SAFETY: the item string is borrowed for this call.
    let item = unsafe { item.str() };
    if player.has_item_cooldown(item) {
        return false;
    }
    if ticks > 0 {
        player.set_item_cooldown(item, ticks);
    }
    true
}

pub unsafe extern "C" fn player_damage_held_item(raw: abi::EntityRef, amount: u32) -> bool {
    // SAFETY: entity is borrowed for this call.
    let (Some(player), Ok(amount)) = (
        (unsafe { entity(raw) }).and_then(EntityBase::get_player),
        i32::try_from(amount),
    ) else {
        return false;
    };
    player.damage_held_item(amount)
}

pub unsafe extern "C" fn player_reset_attack(raw: abi::EntityRef) -> bool {
    // SAFETY: entity is borrowed for this call.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    player.last_attacked_ticks.store(0, Ordering::Relaxed);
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
                    && stack.item.registry_key.contains(':')
                    && !stack.item.registry_key.starts_with("minecraft:")
            })
        {
            flags |= abi::ENTITY_NO_MOD_EQUIPMENT;
        }
    }
    flags
}

pub unsafe extern "C" fn seat_occupant(raw: abi::EntityRef, index: usize) -> i32 {
    // SAFETY: the entity is live for the callback.
    let Some(vehicle) = (unsafe { entity(raw) }).map(EntityBase::get_entity) else {
        return -1;
    };
    if vehicle.is_removed() {
        return -1;
    }
    // Match the engine's passenger-then-seat lock order.
    let passengers = vehicle
        .passengers()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    passengers
        .iter()
        .map(|rider| rider.get_entity())
        .find(|rider| !rider.is_removed() && vehicle.passenger_seat(rider.entity_id) == Some(index))
        .map_or(-1, |rider| rider.entity_id)
}

pub unsafe extern "C" fn damage_blocking_item(raw: abi::EntityRef, wear: u32) -> bool {
    use pumpkin_core::entity::player::statistics::StatisticCategory;
    use pumpkin_data::data_component_impl::EquipmentSlot;
    use pumpkin_util::Hand;
    // SAFETY: the entity is borrowed for this call.
    let (Some(player), Ok(wear)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        i32::try_from(wear),
    ) else {
        return false;
    };
    let living = &player.living_entity;
    if !living.is_blocking() {
        return false;
    }
    let Some(hand) = *crate::lock(&living.active_hand) else {
        return false;
    };
    let held = player.inventory().get_stack_in_hand(hand);
    if held.is_empty()
        || !crate::lock(&living.item_in_use)
            .as_ref()
            .is_some_and(|active| active.are_items_and_components_equal(&held))
    {
        return false;
    }
    player.increment_stat(StatisticCategory::Used, i32::from(held.item.id), 1);
    if wear > 0 {
        let equipment = match hand {
            Hand::Right => &EquipmentSlot::MAIN_HAND,
            Hand::Left => &EquipmentSlot::OFF_HAND,
        };
        if player.damage_item_in_slot(equipment, wear)
            && player.inventory().get_stack_in_hand(hand).is_empty()
        {
            living.clear_active_hand();
            let world = player.world();
            let position = player.get_entity().pos.load();
            world.play_sound_fine(
                pumpkin_data::sound::Sound::ItemShieldBreak,
                pumpkin_data::sound::SoundCategory::Players,
                &position,
                0.8,
                1.0,
            );
        }
    }
    true
}

pub unsafe extern "C" fn item_frame(
    raw: abi::EntityRef,
    support: *mut abi::Pos,
    face: *mut u8,
    out: abi::Sink,
) -> bool {
    use pumpkin_core::entity::decoration::item_frame::ItemFrameEntity;
    // SAFETY: entity and writable outputs are borrowed during the call.
    let (Some(frame), Some(support), Some(face)) = (
        unsafe { entity(raw) }.and_then(|base| base.cast_any().downcast_ref::<ItemFrameEntity>()),
        unsafe { support.as_mut() },
        unsafe { face.as_mut() },
    ) else {
        return false;
    };
    let base = frame.get_entity();
    if base.is_removed() {
        return false;
    }
    let outward = frame.get_facing();
    let block = base.block_pos.load().offset(outward.opposite().to_offset());
    let bytes = frame
        .get_item()
        .to_nbt()
        .map(|stack| Nbt::from(stack).write_canonical());
    if bytes
        .as_ref()
        .is_some_and(|bytes| bytes.len() > abi::MAX_STACK_BYTES)
    {
        return false;
    }
    *support = abi::Pos {
        x: block.0.x,
        y: block.0.y,
        z: block.0.z,
    };
    *face = outward.to_index();
    // SAFETY: the output bytes are valid until the synchronous callback returns.
    unsafe {
        (out.put)(
            out.ctx,
            0,
            abi::Str::new(bytes.as_deref().unwrap_or_default()),
        );
    };
    true
}

pub unsafe extern "C" fn controlling_passenger(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is live for the callback.
    (unsafe { entity(raw) })
        .filter(|vehicle| !vehicle.get_entity().is_removed())
        .and_then(EntityBase::get_controlling_passenger)
        .map_or(-1, |rider| rider.get_entity().entity_id)
}

pub unsafe extern "C" fn move_by(raw: abi::EntityRef, delta: abi::Vec3) {
    // SAFETY: the entity is live for the callback.
    if let (Some(base), Some(delta)) = (unsafe { entity(raw) }, finite(delta)) {
        base.get_entity().move_entity(base, delta);
    }
}

pub unsafe extern "C" fn set_position(raw: abi::EntityRef, position: abi::Vec3) {
    // SAFETY: the entity is live for the callback.
    if let (Some(base), Some(position)) = (unsafe { entity(raw) }, finite(position)) {
        base.get_entity().set_pos(position);
    }
}

pub unsafe extern "C" fn teleport_with_passengers(
    raw: abi::EntityRef,
    position: abi::Vec3,
    portal_particles: u8,
    context: *mut c_void,
    after_vehicle: unsafe extern "C" fn(*mut c_void, bool),
) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let (Some(vehicle), Some(position)) = (unsafe { entity(raw) }, finite(position)) else {
        return false;
    };
    let base = vehicle.get_entity();
    let origin = base.pos.load();
    let world = base.world.load_full();
    pumpkin_core::entity::teleport_with_passengers(vehicle, position, || {
        let mut payload = Vec::with_capacity(70);
        if payload.write_var_int(&base.entity_id.into()).is_ok() {
            for coordinate in [
                origin.x, origin.y, origin.z, position.x, position.y, position.z,
            ] {
                payload.extend_from_slice(&coordinate.to_be_bytes());
            }
            let dimensions = base.entity_dimension.load();
            for value in [
                base.yaw.load(),
                base.pitch.load(),
                dimensions.width,
                dimensions.height,
            ] {
                payload.extend_from_slice(&value.to_be_bytes());
            }
            payload.push(portal_particles);
            world.send_to_tracking_players(
                base,
                &CCustomPayload::new("moddedmc:entity_teleport", &payload),
            );
        }
        // SAFETY: the caller supplied a live context for this synchronous callback.
        unsafe { after_vehicle(context, base.is_silent()) };
    })
}

/// The server never simulates a player's movement, so read `xxa` and `zza` off the keys their
/// client last sent.
fn player_input(player: &Player) -> Vector3<f64> {
    let keys = player.last_input.load(Ordering::Relaxed);
    let axis = |positive, negative| {
        f64::from(i8::from(keys & positive != 0) - i8::from(keys & negative != 0))
    };
    Vector3::new(
        axis(SPlayerInput::LEFT, SPlayerInput::RIGHT),
        0.0,
        axis(SPlayerInput::FORWARD, SPlayerInput::BACKWARD),
    )
}

pub unsafe extern "C" fn body(raw: abi::EntityRef, out: *mut abi::EntityBody) -> bool {
    // SAFETY: the entity is live for the callback.
    let (Some(base), false) = (unsafe { entity(raw) }, out.is_null()) else {
        return false;
    };
    let bounds = base.get_entity().bounding_box.load();
    let input = base.get_player().map_or_else(
        || {
            base.get_living_entity()
                .map_or_else(Vector3::default, |living| living.movement_input.load())
        },
        player_input,
    );
    let body = abi::EntityBody {
        min: [bounds.min.x, bounds.min.y, bounds.min.z],
        max: [bounds.max.x, bounds.max.y, bounds.max.z],
        input: [input.x, input.y, input.z],
    };
    // SAFETY: out is a live, aligned EntityBody owned by the caller.
    unsafe { out.write(body) };
    true
}

pub unsafe extern "C" fn reset_fall_distance(raw: abi::EntityRef) {
    // SAFETY: the entity is live for the callback.
    if let Some(living) = unsafe { entity(raw) }.and_then(EntityBase::get_living_entity) {
        living.entity.fall_distance.store(0.0);
    }
}

pub unsafe extern "C" fn reset_player_floating_ticks(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(player) = unsafe { entity(raw) }.and_then(EntityBase::get_player) else {
        return false;
    };
    if let Some(client) = player.client.java() {
        client.reset_flying_ticks();
    }
    true
}

pub unsafe extern "C" fn player_activity(
    raw: abi::EntityRef,
    out: *mut abi::PlayerActivity,
) -> bool {
    // SAFETY: player and output are borrowed for the call.
    let (Some(player), Some(out)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    let e = player.get_entity();
    *out = abi::PlayerActivity {
        burning: e.is_on_fire(),
        sprinting: e.is_sprinting(),
        mining: player.mining.load(Ordering::Relaxed),
    };
    true
}

pub unsafe extern "C" fn player_fall_state(
    raw: abi::EntityRef,
    out: *mut abi::PlayerFallState,
) -> bool {
    // SAFETY: the player and output are borrowed for the call.
    let (Some(player), Some(out)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    let e = player.get_entity();
    let movement = e.movement.load();
    *out = abi::PlayerFallState {
        distance: e.fall_distance.load() as f32,
        movement: [movement.x, movement.y, movement.z],
        falling: player.living_entity.is_alive()
            && !e.on_ground.load(Ordering::Relaxed)
            && e.get_vehicle().is_none()
            && !e.is_in_water()
            && !e.is_fall_flying()
            && !player.is_creative()
            && !player.is_spectator()
            && !player.is_flying()
            && !player.has_effect(&StatusEffect::SLOW_FALLING)
            && movement.y < 0.0,
    };
    true
}

#[derive(Clone, Copy)]
struct HeardEvent {
    cursor: u64,
    name: &'static str,
    position: Vector3<f64>,
    notification_radius: i32,
    source: Option<(i32, [u8; 16])>,
    flags: u32,
    tick: i64,
}

#[derive(Default)]
struct EventJournal {
    cursor: u64,
    worlds: HashMap<Uuid, VecDeque<HeardEvent>>,
}

static EVENTS: Mutex<Option<EventJournal>> = Mutex::new(None);

/// Record only short-lived observations; no entity handles survive event dispatch.
pub fn observe_game_event(
    world: &pumpkin_core::world::World,
    event: pumpkin_data::game_event::GameEvent,
    position: Vector3<f64>,
    context: &pumpkin_core::world::game_event::GameEventContext<'_>,
) {
    let (source, flags) = context.source_entity.map_or((None, 0), |base| {
        let entity = base.get_entity();
        let mut flags = 0;
        if entity.sneaking.load(Ordering::Relaxed) {
            flags |= abi::GAME_EVENT_SOURCE_SNEAKING;
        }
        if entity.is_silent() {
            flags |= abi::GAME_EVENT_SOURCE_SILENT;
        }
        if base.get_player().is_some_and(Player::is_spectator) {
            flags |= abi::GAME_EVENT_SOURCE_SPECTATOR;
        }
        (
            Some((entity.entity_id, *entity.entity_uuid.as_bytes())),
            flags,
        )
    });
    let mut lock = EVENTS.lock().unwrap_or_else(PoisonError::into_inner);
    let journal = lock.get_or_insert_default();
    journal.cursor = journal.cursor.saturating_add(1);
    let cursor = journal.cursor;
    let events = journal.worlds.entry(world.uuid).or_default();
    let tick = world.get_world_age();
    // shortcut: bound the recent-event journal to 4096 events per world; a direct
    // per-listener dispatch would preserve every event in exceptionally dense worlds.
    while events
        .front()
        .is_some_and(|e| tick.saturating_sub(e.tick) > 2)
        || events.len() >= 4096
    {
        events.pop_front();
    }
    events.push_back(HeardEvent {
        cursor,
        name: event.name(),
        position,
        notification_radius: event.notification_radius(),
        source,
        flags,
        tick,
    });
}

pub unsafe extern "C" fn game_events(
    raw_world: WorldRef,
    raw_mob: abi::EntityRef,
    radius: f64,
    after: u64,
    context: *mut c_void,
    visit: abi::GameEventVisit,
) -> u64 {
    // SAFETY: both handles and the callback context are borrowed for this call.
    let (Some(world), Some(mob)) = (unsafe { world(raw_world) }, unsafe { entity(raw_mob) }) else {
        return after;
    };
    if !radius.is_finite() || radius < 0.0 || crate::mobs::registered_kind(mob).is_none() {
        return after;
    }
    let position = mob.get_entity().pos.load();
    let listener = BlockPos::floored_v(position);
    let tick = world.get_world_age();
    let (cursor, matches) = {
        let lock = EVENTS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(journal) = lock.as_ref() else {
            return after;
        };
        let matches: Vec<_> = journal
            .worlds
            .get(&world.uuid)
            .into_iter()
            .flatten()
            .filter(|e| {
                e.cursor > after
                    && tick.saturating_sub(e.tick) <= 2
                    && position.squared_distance_to_vec(&e.position) <= radius * radius
                    && pumpkin_core::world::game_event::notified_area(
                        e.position,
                        e.notification_radius,
                    )
                    .contains(listener.to_f64())
            })
            .copied()
            .collect();
        (journal.cursor, matches)
    };
    for event in matches {
        let id = event.source.map_or(-1, |(id, _)| id);
        let uuid = event
            .source
            .as_ref()
            .map_or(std::ptr::null(), |(_, uuid)| std::ptr::from_ref(uuid));
        // SAFETY: event and its optional UUID live through the synchronous call; no lock is held.
        unsafe {
            visit(
                context,
                Str::new(event.name.as_bytes()),
                abi::Vec3([event.position.x, event.position.y, event.position.z]),
                id,
                uuid,
                event.flags,
                event.tick,
            );
        };
    }
    cursor
}

pub static LIVING_FIRE_STATE: abi::LivingFireStateV1 = abi::LivingFireStateV1 {
    size: std::mem::size_of::<abi::LivingFireStateV1>(),
    burning: living_fire_state,
};

unsafe extern "C" fn living_fire_state(raw: abi::EntityRef) -> i32 {
    // SAFETY: the caller lends a native entity handle for this read.
    let Some(base) = (unsafe { entity(raw) }) else {
        return -1;
    };
    let actor = base.get_entity();
    if actor.is_removed() || base.get_living_entity().is_none() {
        return -1;
    }
    // is_on_fire alone deliberately hides fire on immune actors.
    i32::from(actor.is_on_fire() || actor.fire_ticks.load(Ordering::Relaxed) > 0)
}

pub static LIVING_AREA_EFFECTS: abi::LivingAreaEffectsV1 = abi::LivingAreaEffectsV1 {
    size: size_of::<abi::LivingAreaEffectsV1>(),
    apply: apply_living_area_effects,
};

// Only complete, valid requests enter the world. There is no caller-provided
// radius from an arbitrary center and no callback or reentrant mod code under an index lock.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn apply_living_area_effects(
    raw: abi::EntityRef,
    expansion: abi::Vec3,
    names: *const Str,
    count: usize,
    duration: i32,
    amplifier: u8,
    ambient: bool,
    visible: bool,
) -> bool {
    if !(1..=abi::MAX_LIVING_AREA_EFFECTS).contains(&count)
        || names.is_null()
        || !names.is_aligned()
        || !(1..=1_000_000).contains(&duration)
        || !expansion
            .0
            .iter()
            .all(|n| (0.0..=abi::MAX_LIVING_EFFECT_INFLATION).contains(n))
    {
        return false;
    }
    // SAFETY: the caller provided a borrowed entity and a readable descriptor array.
    let Some(emitter) = (unsafe { entity(raw) }) else {
        return false;
    };
    let emitter = emitter.get_entity();
    if emitter.is_removed() {
        return false;
    }
    let body = emitter.bounding_box.load();
    let lo = [body.min.x, body.min.y, body.min.z];
    let hi = [body.max.x, body.max.y, body.max.z];
    if !(0..3)
        .all(|i| lo[i].is_finite() && hi[i].is_finite() && (0.0..=32.0).contains(&(hi[i] - lo[i])))
    {
        return false;
    }
    // SAFETY: the descriptor array and each ID's bytes are borrowed for this call.
    let Some(kinds) =
        (unsafe { checked_area_effect_ids(std::slice::from_raw_parts(names, count)) })
    else {
        return false;
    };
    let radius = Vector3::new(expansion.0[0], expansion.0[1], expansion.0[2]);
    let area = BoundingBox::new(body.min - radius, body.max + radius);
    let world = emitter.world.load_full();
    // Native spatial index snapshots matching actor objects plus players exactly
    // once before applying any effects. No mod-side growing list or skip/rescan.
    let mut targets = world.get_all_at_box(&area);
    // A plugin could register a live player in both world registries. Deduplicate
    // the native snapshot in place; no second actor-sized allocation or mod callback.
    // Pulses use ascending in-world ID order; callers must not assume insertion order.
    targets.sort_unstable_by_key(|target| target.get_entity().entity_id);
    targets.dedup_by_key(|target| target.get_entity().entity_id);
    for target in targets {
        let entity = target.get_entity();
        if entity.entity_id == emitter.entity_id {
            continue;
        }
        let Some(living) = target.get_living_entity() else {
            continue;
        };
        for &effect_type in &kinds {
            // A preceding effect can move/remove an actor; never act across worlds.
            if entity.is_removed() || !Arc::ptr_eq(&world, &entity.world.load()) {
                break;
            }
            let effect = Effect {
                effect_type,
                duration,
                amplifier,
                ambient,
                show_particles: visible,
                show_icon: visible,
                blend: false,
            };
            if let Some(player) = target.get_player() {
                player.add_effect(effect);
            } else {
                living.add_effect(effect);
            }
        }
    }
    true
}

// SAFETY: every non-null, in-range name pointer must refer to its declared readable bytes.
unsafe fn checked_area_effect_ids(names: &[Str]) -> Option<Vec<&'static StatusEffect>> {
    if !(1..=abi::MAX_LIVING_AREA_EFFECTS).contains(&names.len()) {
        return None;
    }
    let mut kinds = Vec::with_capacity(names.len());
    for name in names {
        if name.ptr.is_null() || !(1..=256).contains(&name.len) {
            return None;
        }
        // SAFETY: the descriptor is a checked, call-scoped string borrow.
        let kind = pumpkin_core::entity::effect::resolve_status_effect(unsafe { name.str() })?;
        if kinds.contains(&kind) {
            return None;
        }
        kinds.push(kind);
    }
    Some(kinds)
}

#[cfg(test)]
mod living_area_effect_tests {
    use super::{Str, checked_area_effect_ids};
    #[test]
    fn mixed_invalid_and_alias_duplicates_never_admit_a_partial_pulse() {
        let names = [
            Str::from("minecraft:poison"),
            Str::from("minecraft:nausea"),
            Str::from("minecraft:blindness"),
        ];
        // SAFETY: all names in these arrays are valid static string borrows.
        unsafe {
            assert!(matches!(
                checked_area_effect_ids(&names).as_deref(),
                Some([first, second, third])
                    if first.id != second.id && first.id != third.id && second.id != third.id
            ));
            assert!(
                checked_area_effect_ids(&[names[0], Str::from("missing:no_such_status")]).is_none()
            );
            assert!(checked_area_effect_ids(&[names[0], Str::from("poison")]).is_none());
            assert!(checked_area_effect_ids(&[]).is_none());
            assert!(checked_area_effect_ids(&[Str::EMPTY]).is_none());
            assert!(checked_area_effect_ids(&[names[0]; 9]).is_none());
        }
    }
}

pub unsafe extern "C" fn add_effect(
    raw: abi::EntityRef,
    effect: Str,
    duration: i32,
    amplifier: u8,
    ambient: bool,
    visible: bool,
) -> bool {
    // SAFETY: forwards the same borrowed handles for this call.
    unsafe { add_effect_with_flags(raw, effect, duration, amplifier, ambient, visible, visible) }
}

pub unsafe extern "C" fn add_effect_with_flags(
    raw: abi::EntityRef,
    effect: Str,
    duration: i32,
    amplifier: u8,
    ambient: bool,
    show_particles: bool,
    show_icon: bool,
) -> bool {
    // SAFETY: the entity is live and the id is borrowed for the call.
    let (Some(base), name) = (unsafe { entity(raw) }, unsafe { effect.str() }) else {
        return false;
    };
    let Some(effect_type) = pumpkin_core::entity::effect::resolve_status_effect(name) else {
        return false;
    };
    let effect = Effect {
        effect_type,
        duration,
        amplifier,
        ambient,
        show_particles,
        show_icon,
        blend: false,
    };
    if let Some(player) = base.get_player() {
        player.add_effect(effect);
    } else if let Some(living) = base.get_living_entity() {
        living.add_effect(effect);
    } else {
        return false;
    }
    true
}

pub unsafe extern "C" fn has_effect(raw: abi::EntityRef, effect: Str) -> bool {
    // SAFETY: the entity and effect id are borrowed for this call.
    let (Some(base), name) = (unsafe { entity(raw) }, unsafe { effect.str() }) else {
        return false;
    };
    let Some(effect) = pumpkin_core::entity::effect::resolve_status_effect(name) else {
        return false;
    };
    base.get_player().map_or_else(
        || {
            base.get_living_entity()
                .is_some_and(|living| living.has_effect(effect))
        },
        |player| player.has_effect(effect),
    )
}

pub unsafe extern "C" fn step_height(raw: abi::EntityRef) -> f64 {
    // SAFETY: the entity is live for the callback.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_living_entity)
        .map_or(f64::NAN, |living| {
            living.get_attribute_base(&Attributes::STEP_HEIGHT)
        })
}

pub unsafe extern "C" fn set_step_height(raw: abi::EntityRef, value: f64) {
    // SAFETY: the entity is live for the callback.
    let living = unsafe { entity(raw) }.and_then(EntityBase::get_living_entity);
    if let (Some(living), true) = (living, value.is_finite()) {
        living.set_attribute_base(&Attributes::STEP_HEIGHT, value);
    }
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
        for found in world.entities.load().iter() {
            if skip_non_living && found.get_living_entity().is_none() {
                continue;
            }
            if found.get_entity().bounding_box.load().intersects(&aabb) {
                pumpkin_core::world::entity_islands::check_reached(found.get_entity().entity_id);
                visit(found.as_ref());
            }
        }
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

pub unsafe extern "C" fn spawn_carrier(
    raw: WorldRef,
    kind: u8,
    position: abi::Vec3,
    key: Str,
    nbt: Str,
) -> i32 {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(position)) = (unsafe { world(raw) }.and_then(shared), finite(position))
    else {
        return -1;
    };
    let entity_type = match kind {
        abi::CARRIER_MARKER => &EntityType::MARKER,
        abi::CARRIER_SEAT | abi::CARRIER_TAMEABLE_SEAT => &EntityType::ITEM_DISPLAY,
        _ => return -1,
    };
    if world
        .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
        .is_none()
    {
        return -1;
    }
    let carrier = from_type(entity_type, position, &world, Uuid::new_v4());
    if kind == abi::CARRIER_TAMEABLE_SEAT {
        use pumpkin_core::entity::decoration::display::ItemDisplayEntity;

        let Some(seat) = carrier.cast_any().downcast_ref::<ItemDisplayEntity>() else {
            return -1;
        };
        seat.enable_tameable_seat();
    }
    // SAFETY: the caller borrows the key and NBT for this call.
    if key.len != 0 && !unsafe { store_data(carrier.get_entity(), key, nbt) } {
        return -1;
    }
    let id = carrier.get_entity().entity_id;
    if world.spawn_entity(carrier) { id } else { -1 }
}

pub unsafe extern "C" fn discard(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let entity = base.get_entity();
    if base.get_player().is_some() || entity.removed.load(Ordering::Acquire) {
        return false;
    }
    entity.world.load().discard_entity(base)
}

pub unsafe extern "C" fn burning_raid_banner(raw: abi::EntityRef) -> bool {
    use pumpkin_core::entity::{item::ItemEntity, mob::raider::create_ominous_banner};
    // SAFETY: the entity is borrowed for the call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if !base.get_entity().is_on_fire() {
        return false;
    }
    let Some(item) = base.cast_any().downcast_ref::<ItemEntity>() else {
        return false;
    };
    item.get_item_stack()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .are_equal(&create_ominous_banner())
}

pub unsafe extern "C" fn discard_villager(raw: abi::EntityRef, release_job_site: bool) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: the entity remains borrowed throughout the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if base.cast_any().downcast_ref::<VillagerEntity>().is_none()
        || crate::mobs::registered_kind(base).is_some()
    {
        return false;
    }
    let Some(mob) = base.get_mob() else {
        return false;
    };
    // SAFETY: the same borrowed entity remains live even after removal.
    if !unsafe { discard(raw) } {
        return false;
    }
    release_villager_pois(mob, release_job_site);
    true
}

pub fn release_villager_pois(mob: &dyn pumpkin_core::entity::mob::Mob, release_job_site: bool) {
    use pumpkin_core::entity::ai::brain::{
        behavior::poi_walk::release_poi::release_poi, memory::types,
    };
    mob.get_mob_entity().with_brain(mob, |brain| {
        for memory in [types::HOME, types::MEETING_POINT] {
            release_poi(brain, mob, memory);
        }
        if release_job_site {
            release_poi(brain, mob, types::JOB_SITE);
        }
    });
}

/// Journal an opaque caller-owned inventory replacement with a root entity removal.
pub fn commit_journal_discard(
    path: &std::path::Path,
    archive: crate::menu_checkpoint::transfer::Edit,
    id: Uuid,
    before: Vec<u8>,
    storage: &mut impl crate::menu_checkpoint::transfer::Storage,
) -> crate::saved_data::TransferOutcome {
    use crate::menu_checkpoint::transfer::ReplayError;
    let Some(transfer) = discard_drop_transfer(archive, id, before, &[]) else {
        return crate::saved_data::TransferOutcome::Rejected(ReplayError::Stale);
    };
    crate::saved_data::commit_persisted_archive_transfer(path, &transfer, storage)
}

pub fn discard_drop_transfer(
    archive: crate::menu_checkpoint::transfer::Edit,
    id: Uuid,
    before: Vec<u8>,
    plans: &[crate::menu_checkpoint::DropPlan],
) -> Option<crate::menu_checkpoint::transfer::Transfer> {
    let mut transfer = death_drop_transfer(id, before, plans)?;
    transfer.edits.insert(0, archive);
    Some(transfer)
}

#[derive(Default)]
struct DiscardPlan {
    replacement: Option<Vec<u8>>,
    stacks: Vec<Vec<u8>>,
    terrain_drops: Option<Vec<crate::menu_checkpoint::DropPlan>>,
    invalid: bool,
}

unsafe extern "C" fn collect_discard_plan(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the host provides this live synchronous sink context.
    let plan = unsafe { &mut *ctx.cast::<DiscardPlan>() };
    if key != 0
        || plan.replacement.is_some()
        || bytes.len > abi::MAX_SAVED_DATA_BYTES
        || (bytes.len != 0 && bytes.ptr.is_null())
    {
        plan.invalid = true;
        return;
    }
    // SAFETY: the bounded bytes are borrowed for the sink call.
    plan.replacement = Some(unsafe { bytes.bytes() }.to_vec());
}

unsafe extern "C" fn collect_discard_drop_plan(ctx: *mut c_void, key: u64, bytes: Str) {
    if key == 0 {
        // SAFETY: this sink uses the same live context as the archive-only sink.
        unsafe { collect_discard_plan(ctx, key, bytes) };
        return;
    }
    // SAFETY: the host owns the live synchronous sink context.
    let plan = unsafe { &mut *ctx.cast::<DiscardPlan>() };
    if plan.replacement.is_none()
        || key != plan.stacks.len() as u64 + 1
        || plan.stacks.len() >= abi::MAX_BLOCK_BREAK_DROPS
        || bytes.len == 0
        || bytes.len > abi::MAX_STACK_BYTES
        || bytes.ptr.is_null()
    {
        plan.invalid = true;
        return;
    }
    // SAFETY: the validated stack bytes are borrowed until this call returns.
    plan.stacks.push(unsafe { bytes.bytes() }.to_vec());
}

#[allow(clippy::too_many_lines)]
fn journal_discard(
    world: &pumpkin_core::world::World,
    actor: &Entity,
    archive: Option<(u64, Option<&[u8]>)>,
    plan: impl FnOnce(NbtCompound) -> Option<DiscardPlan>,
) -> Option<()> {
    use crate::menu_checkpoint::{
        self,
        transfer::entity::{self as image, DiscardEntityStorage},
    };
    use crate::saved_data::{self, TransferOutcome};

    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || actor.get_vehicle().is_some()
        || !std::ptr::eq(world, actor.world.load().as_ref())
    {
        return None;
    }
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let live = world.get_entity_by_id(actor.entity_id)?;
    if !std::ptr::eq(live.get_entity(), actor)
        || !live.saves_with_chunk()
        || live
            .chunk_lifecycle_anchor()
            .is_some_and(|anchor| anchor != pos)
        || actor
            .removal_reason
            .load()
            .is_some_and(|reason| !reason.should_save())
    {
        return None;
    }
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world, candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    let mut checkpoint = menu_checkpoint::transfer::block::wait(
        &server,
        world.root_entity_checkpoint(&gate, pos, id),
    )
    .ok()?;
    if !checkpoint.is_active() {
        return None;
    }
    let mut record = pumpkin_nbt::compound::NbtCompound::new();
    live.write_nbt(&mut record);
    let prior = checkpoint.record().ok()?;
    menu_checkpoint::transfer::block::wait(
        &server,
        checkpoint.replace(prior.as_ref(), Some(&record)),
    )
    .ok()?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let before = image::encode(&dimension, id, &record)?;
    let result = plan(record)?;
    let archive = if let Some((key, expected)) = archive {
        Some(crate::block_output::archive_edit(
            &abi::OutputArchiveEdit {
                key,
                expected_present: expected.is_some(),
                expected: Str::new(expected.unwrap_or_default()),
                replacement: Str::new(result.replacement.as_deref()?),
            },
        )?)
    } else {
        None
    };
    let source = DiscardEntityStorage {
        server: &server,
        checkpoint,
        id,
        dimension,
    };
    let path = saved_data::world_save_path(world);
    let outcome = if result.stacks.is_empty() && result.terrain_drops.is_none() {
        commit_journal_discard(&path, archive?, id, before, &mut { source })
    } else {
        let plans = if let Some(terrain) = result.terrain_drops {
            terrain
        } else {
            let stacks = result
                .stacks
                .iter()
                .map(|stack| Str::new(stack))
                .collect::<Vec<_>>();
            crate::block_output::ground_drop_plans_with(
                world,
                actor.pos.load(),
                &stacks,
                crate::stacks::read_exact_stack,
            )?
        };
        let ids = plans
            .iter()
            .map(menu_checkpoint::DropPlan::id)
            .collect::<Option<Vec<_>>>()?;
        let mut storage = DeathDropStorage {
            id,
            source,
            outputs: crate::block_output::OutputAbsence {
                server: &server,
                world,
                ids: &ids,
            },
        };
        if let Some(archive) = archive {
            let transfer = discard_drop_transfer(archive, id, before, &plans)?;
            saved_data::commit_persisted_archive_transfer(&path, &transfer, &mut storage)
        } else {
            let transfer = death_drop_transfer(id, before, &plans)?;
            saved_data::commit_transfer(&path, &transfer, &mut storage)
        }
    };
    match outcome {
        TransferOutcome::Rejected(_) => return None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("entity discard requires recovery")
        }
        TransferOutcome::Applied => {}
    }
    // The world checkpoint stays held until normal disposal has removed the
    // live source. Do not pre-mark it removed: that makes disposal skip the
    // index, tracking packets, and the native actor's removal callback.
    drop(mutation);
    actor.remove();
    Some(())
}

pub unsafe extern "C" fn discard_journaled(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    key: u64,
    expected_present: bool,
    expected: Str,
    ctx: *mut c_void,
    plan: unsafe extern "C" fn(*mut c_void, Str, abi::Sink) -> bool,
) -> bool {
    // SAFETY: the caller provides borrowed handles and a synchronous planner.
    unsafe {
        discard_journaled_impl(
            raw_world,
            raw,
            key,
            expected_present,
            expected,
            ctx,
            plan,
            false,
        )
    }
}

pub unsafe extern "C" fn discard_archive_drops(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    key: u64,
    expected_present: bool,
    expected: Str,
    ctx: *mut c_void,
    plan: unsafe extern "C" fn(*mut c_void, Str, abi::Sink) -> bool,
) -> bool {
    // SAFETY: the caller provides borrowed handles and a synchronous planner.
    unsafe {
        discard_journaled_impl(
            raw_world,
            raw,
            key,
            expected_present,
            expected,
            ctx,
            plan,
            true,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn discard_journaled_impl(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    key: u64,
    expected_present: bool,
    expected: Str,
    ctx: *mut c_void,
    plan: unsafe extern "C" fn(*mut c_void, Str, abi::Sink) -> bool,
    drops: bool,
) -> bool {
    if !crate::content::in_world_tick(raw_world)
        || expected.len > abi::MAX_SAVED_DATA_BYTES
        || (!expected_present && expected.len != 0)
        || (expected.len != 0 && expected.ptr.is_null())
    {
        return false;
    }
    // SAFETY: the world, entity and expected archive bytes are borrowed for this call.
    let (Some(world), Some(base)) = (unsafe { world(raw_world) }, unsafe { entity(raw) }) else {
        return false;
    };
    if base.get_player().is_some() {
        return false;
    }
    // SAFETY: the expected descriptor was checked above.
    let expected = expected_present.then(|| unsafe { expected.bytes() });
    journal_discard(world, base.get_entity(), Some((key, expected)), |record| {
        let bytes = Nbt::from(record).write_canonical();
        if bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES {
            return None;
        }
        let mut result = DiscardPlan::default();
        let sink = abi::Sink {
            ctx: (&raw mut result).cast(),
            put: if drops {
                collect_discard_drop_plan
            } else {
                collect_discard_plan
            },
        };
        // SAFETY: the pure planner and sink borrow only the checkpointed image.
        let accepted = unsafe { plan(ctx, Str::new(&bytes), sink) };
        (accepted && !result.invalid).then_some(result)
    })
    .is_some()
}

pub unsafe extern "C" fn discard_actor_drop(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    expected: Str,
    stack: Str,
) -> bool {
    if !crate::content::in_world_tick(raw_world)
        || expected.len > abi::MAX_ENTITY_DATA_BYTES
        || (expected.len != 0 && expected.ptr.is_null())
        || stack.len == 0
        || stack.len > abi::MAX_STACK_BYTES
        || stack.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the caller borrows the world, actor and bounded byte slices.
    let (Some(world), Some(actor)) = (unsafe { world(raw_world) }, unsafe { entity(raw) }) else {
        return false;
    };
    if actor.get_player().is_some() {
        return false;
    }
    // SAFETY: the descriptors were checked and are borrowed for this call.
    let (expected, stack) = unsafe { (expected.bytes(), stack.bytes()) };
    journal_actor_item_drops(world, actor.get_entity(), expected, vec![stack.to_vec()])
}

/// Settle an exact unmounted native source into ordinary items at its live origin.
pub fn journal_actor_item_drops(
    world: &pumpkin_core::world::World,
    actor: &Entity,
    expected: &[u8],
    stacks: Vec<Vec<u8>>,
) -> bool {
    journal_discard(world, actor, None, |record| {
        (record.get_list("Passengers").is_none_or(<[_]>::is_empty)
            && crate::native_entity::checkpoint_matches(&record, expected))
        .then_some(DiscardPlan {
            stacks,
            ..DiscardPlan::default()
        })
    })
    .is_some()
}

/// The source and its positional payout use the same native retirement
/// transaction; no second tree-specific persistence or direct item spawn.
pub fn journal_terrain_loot(
    world: &pumpkin_core::world::World,
    actor: &Entity,
    expected: &[u8],
    cells: &[(
        pumpkin_util::math::position::BlockPos,
        pumpkin_data::BlockStateId,
    )],
) -> bool {
    use pumpkin_core::world::loot::{LootContextParameters, generate_loot_from_handle};
    use pumpkin_data::{Block, BlockState, item_stack::ItemStack};

    journal_discard(world, actor, None, |record| {
        if !crate::native_entity::is_terrain_capture(&record)
            || !crate::native_entity::checkpoint_matches(&record, expected)
            || record
                .get_list("Passengers")
                .is_some_and(|passengers| !passengers.is_empty())
        {
            return None;
        }
        let mut drops = Vec::new();
        if world.level_info.load().game_rules.block_drops {
            for &(position, state) in cells {
                let params = LootContextParameters {
                    world: Some(world),
                    block_state: Some(BlockState::from_id(state)),
                    position: Some(position.to_centered_f64()),
                    tool: Some(ItemStack::EMPTY.clone()),
                    ..Default::default()
                };
                let block = Block::from_state_id(state);
                let loot = block
                    .loot_table
                    .and_then(|key| world.get_loot_table(key))
                    .map_or_else(
                        || {
                            pumpkin_data::content::item(block.item_id)
                                .filter(|entry| {
                                    entry.block.is_some_and(|owner| owner.id == block.id)
                                })
                                .map_or_else(Vec::new, |entry| vec![ItemStack::new(1, entry.item)])
                        },
                        |table| {
                            generate_loot_from_handle(
                                &table,
                                pumpkin_util::random::get_seed() as i64,
                                &params,
                            )
                        },
                    );
                for stack in loot {
                    if drops.len() == abi::MAX_NATIVE_TERRAIN_LANDING_DROPS {
                        return None;
                    }
                    let center = position.to_centered_f64();
                    drops.push(crate::stacks::ordinary_item_publication(
                        world,
                        abi::Vec3([center.x, center.y, center.z]),
                        stack,
                    )?);
                }
            }
        }
        Some(DiscardPlan {
            terrain_drops: Some(drops),
            ..DiscardPlan::default()
        })
    })
    .is_some()
}

/// One decision removes the source root before any output becomes publishable.
pub fn death_drop_transfer(
    id: Uuid,
    before: Vec<u8>,
    plans: &[crate::menu_checkpoint::DropPlan],
) -> Option<crate::menu_checkpoint::transfer::Transfer> {
    use crate::menu_checkpoint::transfer::{Edit, Target, Transfer};
    let mut edits = Vec::with_capacity(plans.len() + 1);
    edits.push(Edit {
        target: Target::Entity(id),
        before: Some(before),
        after: None,
    });
    for plan in plans {
        edits.push(Edit {
            target: Target::Publication(plan.id()?),
            before: None,
            after: Some(plan.encode()?),
        });
    }
    Some(Transfer {
        id: Uuid::new_v4(),
        edits,
    })
}

pub struct DeathDropStorage<'a, S> {
    pub id: Uuid,
    pub source: S,
    pub outputs: crate::block_output::OutputAbsence<'a>,
}

impl<S: crate::menu_checkpoint::transfer::Storage> crate::menu_checkpoint::transfer::Storage
    for DeathDropStorage<'_, S>
{
    fn read(
        &mut self,
        target: &crate::menu_checkpoint::transfer::Target,
    ) -> Result<Option<Vec<u8>>, crate::menu_checkpoint::transfer::ReplayError> {
        use crate::menu_checkpoint::transfer::Target;
        if *target == Target::Entity(self.id) {
            crate::menu_checkpoint::transfer::Storage::read(&mut self.source, target)
        } else {
            crate::menu_checkpoint::transfer::Storage::read(&mut self.outputs, target)
        }
    }

    fn apply(
        &mut self,
        edit: &crate::menu_checkpoint::transfer::Edit,
    ) -> Result<(), crate::menu_checkpoint::transfer::ReplayError> {
        crate::menu_checkpoint::transfer::Storage::apply(&mut self.source, edit)
    }
}

#[derive(Default)]
struct DeathDropPlan {
    stacks: Vec<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect_death_drop(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the host owns the live synchronous sink context.
    let plan = unsafe { &mut *ctx.cast::<DeathDropPlan>() };
    if key != plan.stacks.len() as u64
        || plan.stacks.len() >= abi::MAX_BLOCK_BREAK_DROPS
        || bytes.len == 0
        || bytes.len > abi::MAX_STACK_BYTES
        || bytes.ptr.is_null()
    {
        plan.invalid = true;
        return;
    }
    // SAFETY: the bounded bytes remain borrowed for this call.
    plan.stacks.push(unsafe { bytes.bytes() }.to_vec());
}

/// Called on the serial server tick, outside the entity mutation guard.
pub fn journal_death_drops(
    world: &pumpkin_core::world::World,
    actor: &Entity,
    kind: &str,
    plan: abi::MobDeathDropsFn,
) -> Option<()> {
    use crate::menu_checkpoint::{
        self,
        transfer::entity::{self as image, LiveEntityStorage},
    };
    use crate::saved_data::{self, TransferOutcome};
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || actor.get_vehicle().is_some()
        || !std::ptr::eq(world, actor.world.load().as_ref())
    {
        return None;
    }
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world, candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    if record
        .get_list("Passengers")
        .is_some_and(|list| !list.is_empty())
        || record.get_numeric_float("Health")? > 0.0
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(world)?;
    let before = image::encode(&dimension, id, &record)?;
    let record = Nbt::from(record).write_canonical();
    if record.len() > abi::MAX_BLOCK_ENTITY_BYTES {
        return None;
    }
    let mut result = DeathDropPlan::default();
    let sink = abi::Sink {
        ctx: (&raw mut result).cast(),
        put: collect_death_drop,
    };
    // SAFETY: the pure planner and sink borrow only the checkpointed image.
    if !unsafe { plan(Str::new(kind.as_bytes()), Str::new(&record), sink) } || result.invalid {
        return None;
    }
    let stacks: Vec<_> = result.stacks.iter().map(|stack| Str::new(stack)).collect();
    let plans = crate::block_output::ground_drop_plans(world, actor.pos.load(), &stacks)?;
    let ids = plans
        .iter()
        .map(crate::menu_checkpoint::DropPlan::id)
        .collect::<Option<Vec<_>>>()?;
    let transfer = death_drop_transfer(id, before, &plans)?;
    let mut storage = DeathDropStorage {
        id,
        source: LiveEntityStorage {
            server: &server,
            world,
            gate: &gate,
            pos,
            id,
            dimension,
        },
        outputs: crate::block_output::OutputAbsence {
            server: &server,
            world,
            ids: &ids,
        },
    };
    match saved_data::commit_transfer(&saved_data::world_save_path(world), &transfer, &mut storage)
    {
        TransferOutcome::Rejected(_) => return None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("mob death drops require recovery")
        }
        TransferOutcome::Applied => {}
    }
    actor.removed.store(true, Ordering::Release);
    drop(mutation);
    actor.remove();
    Some(())
}

/// Vanilla `Entity.startRiding(vehicle, force)`. Pumpkin handles mount admission, events and
/// detaching the previous vehicle.
pub unsafe extern "C" fn start_riding(raw: abi::EntityRef, vehicle: i32, force: bool) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    start_riding_in_seat(base, vehicle, force, None)
}

pub fn start_riding_in_seat(
    base: &dyn EntityBase,
    vehicle: i32,
    force: bool,
    seat: Option<usize>,
) -> bool {
    start_riding_resolved(base, vehicle, None, force, seat)
}

/// Mount using the exact borrowed vehicle identity, not just its numeric id.
pub fn start_riding_in_exact_seat(
    base: &dyn EntityBase,
    vehicle: &Entity,
    force: bool,
    seat: usize,
) -> bool {
    start_riding_resolved(base, vehicle.entity_id, Some(vehicle), force, Some(seat))
}

fn start_riding_resolved(
    base: &dyn EntityBase,
    vehicle: i32,
    expected_vehicle: Option<&Entity>,
    force: bool,
    seat: Option<usize>,
) -> bool {
    let rider = base.get_entity();
    let world = rider.world.load();
    let (Some(rider_arc), Some(vehicle)) = (
        world.get_entity_by_id(rider.entity_id),
        world.get_entity_by_id(vehicle),
    ) else {
        return false;
    };
    let target = vehicle.get_entity();
    // The world index can have replaced either id since the callback borrowed
    // its entity. Reject that incarnation instead of mounting the replacement.
    if !std::ptr::eq(rider, rider_arc.get_entity())
        || expected_vehicle.is_some_and(|expected| !std::ptr::eq(expected, target))
        || rider.is_removed()
        || target.is_removed()
        || !Arc::ptr_eq(&world, &rider.world.load())
        || !Arc::ptr_eq(&world, &target.world.load())
    {
        return false;
    }
    let rides_target = |entity: &Entity| {
        entity
            .get_vehicle()
            .is_some_and(|current| std::ptr::eq(current.get_entity(), target))
    };
    if target.entity_id == rider.entity_id || rides_target(rider) {
        return false;
    }
    // Vanilla refuses a vehicle that already rides this entity, directly or further down.
    let mut below = target.get_vehicle();
    for _ in 0..MAX_RIDE_DEPTH {
        let Some(next) = below else { break };
        if next.get_entity().entity_id == rider.entity_id {
            return false;
        }
        below = next.get_entity().get_vehicle();
    }
    // Let native admission enforce each vehicle's actual capacity (for example,
    // two seats in an ordinary boat and one in a chest boat).
    if !force && rider.sneaking.load(Ordering::Relaxed) {
        return false;
    }
    target.add_passenger_in_seat(vehicle.clone(), rider_arc, force, seat) && rides_target(rider)
}

pub unsafe extern "C" fn stop_riding(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let rider = base.get_entity();
    let Some(vehicle) = rider.get_vehicle() else {
        return false;
    };
    vehicle.get_entity().remove_passenger(rider.entity_id);
    true
}

pub unsafe extern "C" fn launch_from_vehicle(
    rider: abi::EntityRef,
    vehicle: abi::EntityRef,
    position: abi::Vec3,
    velocity: abi::Vec3,
    spin_ticks: u8,
) -> bool {
    // SAFETY: both references are borrowed for this synchronous call.
    let (Some(rider), Some(vehicle), Some(position), Some(velocity)) = (
        unsafe { entity(rider) },
        unsafe { entity(vehicle) },
        finite(position),
        finite(velocity),
    ) else {
        return false;
    };
    let base = rider.get_entity();
    let vehicle = vehicle.get_entity();
    if !base.is_alive()
        || base.is_removed()
        || velocity.length_squared() > 16.0 * 16.0
        || (position - vehicle.pos.load()).length_squared() > 8.0 * 8.0
        || !base
            .get_vehicle()
            .is_some_and(|current| std::ptr::eq(current.get_entity(), vehicle))
        || base
            .world
            .load()
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return false;
    }
    vehicle.remove_passenger_before_teleport(base.entity_id);
    if base.get_vehicle().is_some() || base.is_removed() {
        return false;
    }
    base.set_pos(position);
    if spin_ticks != 0
        && let Some(player) = rider.get_player()
    {
        player.start_auto_spin_attack(
            i32::from(spin_ticks),
            0.0,
            pumpkin_data::item_stack::ItemStack::EMPTY.clone(),
            None,
        );
    }
    let _mutation = base.checkpoint_mutation();
    base.velocity.store(velocity);
    base.velocity_dirty.store(true, Ordering::Relaxed);
    base.mark_hurt();
    true
}

pub unsafe extern "C" fn vehicle(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is live for the callback.
    unsafe { entity(raw) }
        .and_then(|base| base.get_entity().get_vehicle())
        .map_or(0, |vehicle| vehicle.get_entity().entity_id)
}

pub unsafe extern "C" fn has_indirect_passenger(raw: abi::EntityRef, other: i32) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let mut pending = vec![(riders(base.get_entity()), 0)];
    while let Some((passengers, depth)) = pending.pop() {
        for passenger in passengers {
            let passenger = passenger.get_entity();
            if passenger.entity_id == other {
                return true;
            }
            if depth < MAX_RIDE_DEPTH {
                pending.push((riders(passenger), depth + 1));
            }
        }
    }
    false
}

fn riders(entity: &Entity) -> Vec<Arc<dyn EntityBase>> {
    entity
        .passengers()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// A mod data key: a vanilla `ResourceLocation` path, so it can't collide with odd NBT names.
pub fn data_key<'a>(key: Str) -> Option<&'a str> {
    if key.len == 0 || key.len > abi::MAX_ENTITY_DATA_KEY {
        return None;
    }
    // SAFETY: the caller borrows the key for this call.
    let key = unsafe { key.str() };
    key.bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'/' | b':'))
        .then_some(key)
}

/// Reads the abilities flag vanilla `Player.mayBuild()` returns.
pub unsafe extern "C" fn may_build(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is live for the callback.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_player)
        .is_some_and(|player| {
            player
                .abilities
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .allow_modify_world
        })
}

pub unsafe extern "C" fn opaque_data(raw: abi::EntityRef, key: Str, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed during this synchronous read.
    let (Some(base), Some(key)) = (unsafe { entity(raw) }, data_key(key)) else {
        return false;
    };
    let saved = crate::lock(base.get_entity().custom_data())
        .get(key)
        .cloned();
    let Some(pumpkin_nbt::tag::NbtTag::ByteArray(bytes)) = saved else {
        return false;
    };
    let bytes: Vec<u8> = bytes.iter().map(|&byte| byte as u8).collect();
    // SAFETY: bytes remain live until the sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn set_opaque_data(raw: abi::EntityRef, key: Str, bytes: Str) -> bool {
    use pumpkin_nbt::tag::NbtTag;
    // SAFETY: the entity is borrowed during this synchronous mutation.
    let (Some(base), Some(key)) = (unsafe { entity(raw) }, data_key(key)) else {
        return false;
    };
    if bytes.len > abi::MAX_ENTITY_DATA_BYTES || (bytes.len != 0 && bytes.ptr.is_null()) {
        return false;
    }
    let value = if bytes.len == 0 {
        None
    } else {
        // SAFETY: the checked nonempty buffer is borrowed for this call.
        Some(NbtTag::ByteArray(
            unsafe { bytes.bytes() }
                .iter()
                .map(|&byte| byte as i8)
                .collect(),
        ))
    };
    let base = base.get_entity();
    let _mutation = base.checkpoint_mutation();
    let mut saved = crate::lock(base.custom_data());
    if let Some(value) = value {
        saved.child_tags.insert(key.into(), value);
    } else {
        saved.child_tags.remove(key);
    }
    true
}

pub unsafe extern "C" fn data(raw: abi::EntityRef, key: Str, out: abi::Sink) -> bool {
    // SAFETY: the entity is live for the callback.
    let (Some(entity), Some(key)) = (unsafe { entity(raw) }, data_key(key)) else {
        return false;
    };
    let saved = entity
        .get_entity()
        .custom_data()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_compound(key)
        .cloned();
    let Some(saved) = saved else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    // SAFETY: the bytes are live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn set_data(raw: abi::EntityRef, key: Str, nbt: Str) -> bool {
    // SAFETY: the entity is live for the callback; the caller borrows key and NBT for it.
    unsafe { entity(raw) }.is_some_and(|base| unsafe { store_data(base.get_entity(), key, nbt) })
}

/// Commit both opaque owners under the same durable archive decision.
pub fn commit_journal_data(
    path: &std::path::Path,
    archive: crate::menu_checkpoint::transfer::Edit,
    entity: crate::menu_checkpoint::transfer::Edit,
    storage: &mut impl crate::menu_checkpoint::transfer::Storage,
) -> crate::saved_data::TransferOutcome {
    crate::saved_data::commit_persisted_archive_transfer(
        path,
        &crate::menu_checkpoint::transfer::Transfer {
            id: Uuid::new_v4(),
            edits: vec![archive, entity],
        },
        storage,
    )
}

#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn compare_data_archive(
    raw: abi::EntityRef,
    key: Str,
    expected: Str,
    replacement: Str,
    archive_key: u64,
    archive_expected: Str,
    archive_replacement: Str,
) -> bool {
    // SAFETY: the entity is borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| base.get_player().is_none()) else {
        return false;
    };
    let Some(key) = data_key(key) else {
        return false;
    };
    let parse = |value: Str| {
        if value.len == 0 {
            return Some(None);
        }
        if value.ptr.is_null() || value.len > abi::MAX_ENTITY_DATA_BYTES {
            return None;
        }
        // SAFETY: the bounded input is borrowed for the synchronous ABI call.
        let bytes = unsafe { value.bytes() };
        let tag = crate::content::read_nbt(bytes)?;
        Some(Some(tag))
    };
    let (Some(expected), Some(replacement)) = (parse(expected), parse(replacement)) else {
        return false;
    };
    let archive_bytes = |value: Str| {
        if value.len == 0 {
            return Some(Vec::new());
        }
        if value.ptr.is_null() || value.len > abi::MAX_SAVED_DATA_BYTES {
            return None;
        }
        // SAFETY: the bounded input is borrowed for the synchronous ABI call.
        Some(unsafe { value.bytes() }.to_vec())
    };
    let (Some(owner), Some(before), Some(after)) = (
        crate::saved_data::output_archive_key(archive_key),
        archive_bytes(archive_expected),
        archive_bytes(archive_replacement),
    ) else {
        return false;
    };
    journal_data(
        base.get_entity(),
        key,
        expected.as_ref(),
        replacement,
        owner,
        before,
        after,
    )
    .is_some()
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn journal_data(
    actor: &Entity,
    key: &str,
    expected: Option<&pumpkin_nbt::compound::NbtCompound>,
    replacement: Option<pumpkin_nbt::compound::NbtCompound>,
    owner: String,
    before: Vec<u8>,
    after: Vec<u8>,
) -> Option<()> {
    use crate::{
        menu_checkpoint::{
            self,
            transfer::{
                Edit, Target,
                entity::{self, LiveEntityStorage},
            },
        },
        saved_data::{self, TransferOutcome},
    };
    let world = actor.world.load_full();
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let _mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || !std::ptr::eq(world.as_ref(), actor.world.load().as_ref())
        || actor.get_vehicle().is_some()
    {
        return None;
    }
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world.as_ref(), candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let mut saved = actor.custom_data().lock().ok()?;
    let saved_matches = if saved.is_empty() {
        !record.child_tags.contains_key("data")
    } else {
        record.get_compound("data") == Some(&*saved)
    };
    if saved.get_compound(key) != expected
        || (expected.is_none() && saved.child_tags.contains_key(key))
        || !saved_matches
        || record
            .get_list("Passengers")
            .is_some_and(|list| !list.is_empty())
    {
        return None;
    }
    let mut next = saved.clone();
    match replacement {
        Some(replacement) => next.put_compound(key, replacement),
        None => {
            next.child_tags.remove(key);
        }
    }
    if next == *saved || before == after {
        return None;
    }
    let mut record_after = record.clone();
    if next.is_empty() {
        record_after.child_tags.remove("data");
    } else {
        record_after.put_compound("data", next.clone());
    }
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let edit = Edit {
        target: Target::Entity(id),
        before: Some(entity::encode(&dimension, id, &record)?),
        after: Some(entity::encode(&dimension, id, &record_after)?),
    };
    let mut storage = LiveEntityStorage {
        server: &server,
        world: &world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    match commit_journal_data(
        &saved_data::world_save_path(&world),
        Edit {
            target: Target::Archive(owner),
            before: Some(before),
            after: Some(after),
        },
        edit,
        &mut storage,
    ) {
        TransferOutcome::Rejected(_) => return None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("entity custom data transfer requires recovery")
        }
        TransferOutcome::Applied => {}
    }
    *saved = next;
    Some(())
}

/// Stores Java named-root NBT under a mod data key, or removes the key for empty NBT.
///
/// # Safety
/// `key` and `nbt` must be live for the call.
pub unsafe fn store_data(entity: &Entity, key: Str, nbt: Str) -> bool {
    let Some(key) = data_key(key) else {
        return false;
    };
    let saved = if nbt.len == 0 {
        None
    } else {
        if nbt.len > abi::MAX_ENTITY_DATA_BYTES {
            return false;
        }
        // SAFETY: the caller borrows the bytes for this call.
        let bytes = unsafe { nbt.bytes() };
        let mut reader = Cursor::new(bytes);
        let Ok(nbt) = Nbt::read(&mut NbtReadHelperJava::new(&mut reader)) else {
            return false;
        };
        if reader.position() != bytes.len() as u64 {
            return false;
        }
        Some(nbt.root_tag)
    };
    let _mutation = entity.checkpoint_mutation();
    let mut data = entity
        .custom_data()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    match saved {
        Some(saved) => {
            data.put_compound(key, saved);
        }
        None => {
            data.child_tags.remove(key);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::namespaced_key_starts_with;

    #[test]
    fn namespaced_key_prefix_matching_handles_vanilla_and_modded_keys() {
        assert!(namespaced_key_starts_with(
            "magistuarmory:steel_sword",
            "magistuarmory:"
        ));
        assert!(!namespaced_key_starts_with(
            "magistuarmory:steel_sword",
            "quark:"
        ));
        assert!(namespaced_key_starts_with(
            "quark:tiny_potato",
            "quark:tiny_potato"
        ));
        assert!(!namespaced_key_starts_with("stone", "magistuarmory:"));
        assert!(namespaced_key_starts_with("stone", "minecraft:"));
        assert!(namespaced_key_starts_with("stone", "minecraft:st"));
        assert!(!namespaced_key_starts_with("stone", "minecraft:dirt"));
        assert!(namespaced_key_starts_with("stone", "mine"));
        assert!(namespaced_key_starts_with("stone", ""));
    }
}
