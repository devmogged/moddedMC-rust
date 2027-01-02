//! `moddedmc:mob_ai`: goals for mod mob types, attached to every mob of the type when it joins a
//! world (spawned or loaded), and the navigation, look and target calls they use.

mod breeding;
mod registered;
mod stateful;
pub use breeding::CUSTOM_BREEDING;
pub use registered::{TABLE as REGISTERED_GOALS, TIMED_GOALS};
pub use stateful::STATEFUL_GOALS;

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    ptr,
    sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use moddedmc_api::abi::{self, EntityRef, Reg, Str, Vec3, WorldRef, code, goal_control};
use pumpkin_core::{
    entity::{
        EntityBase,
        ai::{
            goal::{Controls, Goal, GoalReach, breed::BreedGoal, tempt::TemptGoal},
            pathfinder::{
                Navigator, NavigatorGoal, PathNavigationTrait, node::PathType, path::Path,
                pathfinding_context::PathfindingContext,
            },
            util::default_random_pos,
        },
        living::LivingEntity,
        mob::Mob,
        passive::animal::default_walk_target_value,
    },
    plugin::{
        BoxFuture, Cancellable, EventRwHandler,
        api::events::{
            entity::{
                entity_damage::EntityDamageEvent,
                entity_damage_accepted::{EntityDamageAcceptedEvent, EntityDamageRejectedEvent},
                entity_damage_final::EntityDamageFinalEvent,
                entity_damage_observed::EntityDamageObservedEvent,
                entity_death::EntityDeathEvent,
                entity_regain_health::EntityRegainHealthEvent,
            },
            player::player_interact_entity_event::PlayerInteractEntityEvent,
        },
    },
    server::Server,
    world::World,
};
use pumpkin_data::{
    damage::DamageType, data_component_impl::IDSetContent, entity::EntityType, item::Item,
    tag::Taggable,
};
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};

/// Resolve dynamic damage types through their runtime registry, whose keys
/// are distinct from death-message IDs. Vanilla IDs retain their static names.
pub fn damage_type_name(server: &Server, damage_type: &DamageType) -> String {
    if <DamageType as IDSetContent>::from_id(u16::from(damage_type.id)).is_none()
        && let Some((key, _)) = server
            .datapack_manager
            .get_damage_type_registry_map()
            .into_iter()
            .find(|(_, entry)| entry.damage_type == *damage_type)
    {
        return key;
    }
    IDSetContent::to_string(damage_type)
}

use crate::{
    content::{entity, world},
    mobs, native,
};

pub unsafe extern "C" fn drop_damage_loot(raw: EntityRef, table: Str, damage_type: Str) -> bool {
    use pumpkin_core::world::loot::{LootContextParameters, generate_loot_from_handle};
    use pumpkin_data::attributes::Attributes;
    use std::sync::atomic::Ordering::Relaxed;

    if table.len == 0 || table.len > 256 || damage_type.len == 0 || damage_type.len > 256 {
        return false;
    }
    // SAFETY: the entity and strings are borrowed from the synchronous damage callback.
    let (Some(target), Ok(key), Ok(name)) = (
        unsafe { entity(raw) },
        std::str::from_utf8(unsafe { table.bytes() }),
        std::str::from_utf8(unsafe { damage_type.bytes() }),
    ) else {
        return false;
    };
    let Some((causing, direct)) = DAMAGE_SOURCE.get() else {
        return false;
    };
    let world = target.get_entity().world.load();
    let (Some(server), Some(table)) = (world.server.upgrade(), world.get_loot_table(key)) else {
        return false;
    };
    let Some(damage_type) = server
        .datapack_manager
        .get_damage_type(name)
        .or_else(|| DamageType::from_name(name.strip_prefix("minecraft:").unwrap_or(name)))
    else {
        return false;
    };
    let killer = world.get_entity_by_id(causing);
    let source = world.get_entity_by_id(direct);
    let last_attacker = target
        .get_living_entity()
        .and_then(pumpkin_core::entity::living::LivingEntity::get_last_hurt_by_mob);
    let player = killer
        .as_deref()
        .and_then(|e| e.get_player())
        .or_else(|| last_attacker.as_deref().and_then(|e| e.get_player()));
    let native = target.get_entity();
    let params = LootContextParameters {
        world: Some(&world),
        killed_by_player: Some(player.is_some()),
        luck: player.map_or(0.0, |p| {
            p.living_entity.get_attribute_value(&Attributes::LUCK) as f32
        }),
        this_entity: Some(target),
        killer_entity: killer.as_deref(),
        direct_killer_entity: source.as_deref(),
        position: Some(native.pos.load()),
        world_time: world.level_info.load().day_time as u64,
        damage_type: Some(damage_type),
        is_raining: Some(world.is_raining()),
        is_thundering: Some(world.is_thundering()),
        is_on_fire: Some(native.fire_ticks.load(Relaxed) > 0),
        direct_attacker_weapon: source
            .as_deref()
            .and_then(|e| e.get_living_entity().map(|living| living.held_item(e))),
        ..Default::default()
    };
    let seed = target
        .get_mob()
        .map(|mob| mob.get_mob_entity().death_loot_table_seed.load(Relaxed))
        .filter(|seed| *seed != 0)
        .unwrap_or_else(|| pumpkin_util::random::get_seed() as i64);
    let mut dropped = false;
    for stack in generate_loot_from_handle(&table, seed, &params) {
        if !stack.is_empty() {
            world.drop_stack(&native.block_pos.load(), stack);
            dropped = true;
        }
    }
    dropped
}

pub static MOB_AI: abi::MobAiV1 = abi::MobAiV1 {
    size: size_of::<abi::MobAiV1>(),
    add_goal,
    replace_goals,
    walk_to,
    stop,
    navigating,
    look_at,
    set_target,
    target,
    on_hurt,
    last_hurt_by,
    attack,
    damage_source,
    on_hurt_final,
    on_heal,
    on_armor_wear,
    add_vanilla_tempt,
    add_navigation_goal,
    add_random_swimming,
    add_vanilla_goal,
    strafe,
    set_aggressive,
    can_see,
    add_spawn_goal,
    prepare_horse,
    navigation_score,
    navigation_reaches,
    add_vanilla_avoid,
    start_target_goal,
    configure_navigator,
    navigation_route,
    follow_navigation_route,
    random_ground_position,
    attack_equipped,
    clear_retaliation,
    remember_attacker,
    set_sprinting,
    sample_land_pos,
    land_teleport_clear,
    walk_target_value,
    move_control_target,
    add_vanilla_target,
    idle_ticks,
    set_navigator,
    navigation_waypoint,
    set_aquatic_control,
    request_jump,
    prepare_pack_animal,
    set_flight_control,
    move_control_has_wanted,
    set_climbing,
    random_ground_away,
    active_wooden_door,
    random_ground_toward,
    eye_visibility,
};

unsafe extern "C" fn request_jump(raw: EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the duration of the call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    mob.get_mob_entity().jump_control.jump();
    true
}

pub static PACK_ANIMAL: abi::PackAnimalV1 = abi::PackAnimalV1 {
    size: size_of::<abi::PackAnimalV1>(),
    chest_state: pack_animal_chest_state,
};

unsafe extern "C" fn pack_animal_chest_state(raw: EntityRef) -> i32 {
    // SAFETY: the caller borrows an entity from the current game callback.
    let Some(horse) = (unsafe { entity(raw) })
        .and_then(EntityBase::get_mob)
        .and_then(|mob| mob.as_abstract_horse())
        .filter(|horse| horse.can_carry_chest())
    else {
        return -1;
    };
    i32::from(horse.has_chest())
}

unsafe extern "C" fn prepare_pack_animal(
    raw: EntityRef,
    holder: i32,
    stacks: *const Str,
    count: usize,
) -> bool {
    use pumpkin_inventory::Inventory;
    use pumpkin_nbt::compound::NbtCompound;
    if count > 15 || (count != 0 && stacks.is_null()) {
        return false;
    }
    // SAFETY: the entity and bounded stack descriptors are borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let Some(mob) = base.get_mob() else {
        return false;
    };
    let Some(horse) = mob.as_abstract_horse() else {
        return false;
    };
    let carrier = base.get_entity();
    let kind = carrier.entity_type;
    if horse.is_baby()
        || horse.is_tamed()
        || horse.has_chest()
        || carrier.has_leash_data()
        || (kind != &EntityType::HORSE && kind != &EntityType::MULE && kind != &EntityType::LLAMA)
        || (kind == &EntityType::HORSE && count != 0)
    {
        return false;
    }
    let Some(holder) = carrier.world.load().get_entity_by_id(holder) else {
        return false;
    };
    if !pumpkin_core::entity::can_have_a_leash_attached_to(base, holder.as_ref()) {
        return false;
    }
    let input = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller borrows count stack descriptors for this call; count and null were checked above.
        unsafe { std::slice::from_raw_parts(stacks, count) }
    };
    let Some(cargo) = input
        .iter()
        .copied()
        .map(crate::stacks::read_stack)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if !carrier.leash_to_if_free(&holder) {
        return false;
    }
    if kind == &EntityType::HORSE {
        return horse.tame_and_saddle_for(None);
    }
    if kind == &EntityType::LLAMA {
        // The llama's native mob NBT reader owns its strength/metadata/inventory
        // update. Preserve its generated variant and other native fields.
        let mut nbt = NbtCompound::new();
        mob.mob_write_nbt(&mut nbt);
        nbt.put_int("Strength", 5);
        mob.mob_read_nbt(&nbt);
    }
    horse.set_tamed(true);
    horse.set_chest(true);
    horse.create_inventory();
    let inventory = horse.inventory();
    if cargo.len() > inventory.size() {
        return false;
    }
    for (slot, stack) in cargo.into_iter().enumerate() {
        inventory.set_stack(slot, stack);
    }
    true
}

unsafe extern "C" fn idle_ticks(raw: EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for the duration of the call.
    let Some(living) = (unsafe { entity(raw) })
        .and_then(EntityBase::get_mob)
        .map(|mob| &mob.get_mob_entity().living_entity)
    else {
        return -1;
    };
    living
        .no_action_time
        .load(std::sync::atomic::Ordering::Relaxed)
}

unsafe extern "C" fn walk_target_value(raw: EntityRef, pos: abi::Pos) -> f32 {
    // SAFETY: the entity is borrowed for the duration of the call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return f32::NAN;
    };
    let pos = crate::content::block_pos(pos);
    if !mob.get_entity().world.load().is_loaded(&pos) {
        return f32::NAN;
    }
    mob.get_walk_target_value(&pos)
}

unsafe extern "C" fn move_control_target(raw: EntityRef, target: Vec3, speed: f64) -> bool {
    // SAFETY: the entity is borrowed for the duration of the call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    let [x, y, z] = target.0;
    if !target.0.into_iter().all(f64::is_finite) || !speed.is_finite() || speed < 0.0 {
        return false;
    }
    mob.get_mob_entity()
        .move_control
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .set_wanted_position(x, y, z, speed);
    true
}

unsafe extern "C" fn land_teleport_clear(raw: EntityRef, position: abi::Pos) -> bool {
    use pumpkin_core::entity::ai::pathfinder::node::PathType;

    // SAFETY: the entity is borrowed for this synchronous call.
    let Some(entity) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let base = entity.get_entity();
    let world = base.world.load_full();
    let position = crate::content::block_pos(position);
    if !world.is_loaded(&position) {
        return false;
    }
    let origin = base.block_pos.load();
    let mut context = PathfindingContext::new(origin.0, world.clone());
    context.get_land_node_type(position.0) == PathType::Walkable
        && world.no_collision(
            entity,
            base.bounding_box
                .load()
                .at_pos(BlockPos(position.0 - origin.0)),
        )
}

unsafe extern "C" fn sample_land_pos(
    raw: EntityRef,
    horizontal: i32,
    vertical: i32,
    away_from: Vec3,
    away: bool,
    output: *mut Vec3,
) -> bool {
    use pumpkin_core::entity::ai::util::land_random_pos;
    if !(1..=64).contains(&horizontal)
        || !(0..=32).contains(&vertical)
        || output.is_null()
        || !away_from.0.into_iter().all(f64::is_finite)
    {
        return false;
    }
    // SAFETY: the mob is borrowed for this synchronous call.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return false;
    };
    let [x, y, z] = away_from.0;
    let position = if away {
        land_random_pos::get_pos_away(mob, horizontal, vertical, Vector3::new(x, y, z))
    } else {
        land_random_pos::get_pos(mob, horizontal, vertical)
    };
    let Some(position) = position else {
        return false;
    };
    // SAFETY: the caller provides storage for the output vector.
    unsafe { output.write(Vec3([position.x, position.y, position.z])) };
    true
}

unsafe extern "C" fn remember_attacker(raw: EntityRef, attacker: i32) -> bool {
    // SAFETY: the entity is borrowed for this synchronous call.
    let Some(base) =
        (unsafe { entity(raw) }).filter(|base| crate::mobs::registered_kind(*base).is_some())
    else {
        return false;
    };
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    if attacker == -1 {
        living.set_last_hurt_by_mob(None);
        return true;
    }
    let Some(target) = base.get_entity().world.load().get_entity_by_id(attacker) else {
        return false;
    };
    if attacker == base.get_entity().entity_id
        || !target.get_entity().is_alive()
        || target.get_living_entity().is_none()
    {
        return false;
    }
    living.set_last_hurt_by_mob(Some(target.as_ref()));
    true
}

unsafe extern "C" fn set_sprinting(raw: EntityRef, sprinting: bool) -> bool {
    // SAFETY: the entity is borrowed for this synchronous call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if base.get_entity().is_sprinting() != sprinting {
        if crate::mobs::registered_kind(base).is_none() {
            return false;
        }
        base.set_sprinting(sprinting);
    }
    true
}

pub static GOAL_CONTROL: abi::MobGoalControlV1 = abi::MobGoalControlV1 {
    size: size_of::<abi::MobGoalControlV1>(),
    add: add_native_goal,
    remove: remove_native_goal,
    clear: clear_native_goals,
    set_target: set_managed_target,
    target,
    on_target_changed,
    target_predicates,
};

pub static PIG_LITTERS: abi::PigLittersV1 = abi::PigLittersV1 {
    size: size_of::<abi::PigLittersV1>(),
    set_litter: set_pig_litter,
};

unsafe extern "C" fn set_pig_litter(
    reg: Reg,
    low: u32,
    high: u32,
    golden_carrots: bool,
    min: u32,
    max: u32,
) -> i32 {
    use pumpkin_core::entity::passive::pig::{PigLitter, has_pig_litter};
    if low == 0 || high == 0 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod owns this live registration.
    let slot = &mut unsafe { native::staging(reg) }.pig_litter;
    if slot.is_some() || has_pig_litter() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(PigLitter {
        base: [low, high],
        golden_carrot_bonus: golden_carrots.then_some([min, max]),
    });
    code::OK
}

pub static ARMOR_STANDS: abi::ArmorStandsV1 = abi::ArmorStandsV1 {
    size: size_of::<abi::ArmorStandsV1>(),
    enable_arms: enable_stand_arms,
};

const unsafe extern "C" fn enable_stand_arms(reg: Reg) {
    // SAFETY: the mod owns this live registration.
    unsafe { native::staging(reg) }.stand_arms = true;
}

pub static EQUINE_SWIMMING: abi::EquineSwimmingV1 = abi::EquineSwimmingV1 {
    size: size_of::<abi::EquineSwimmingV1>(),
    set_lift: set_equine_lift,
};

unsafe extern "C" fn set_equine_lift(reg: Reg, distance: f64) -> i32 {
    if !(0.0 < distance && distance <= 1.0) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the mod owns this live registration.
    let slot = &mut unsafe { native::staging(reg) }.equine_lift;
    if slot.is_some() || pumpkin_core::entity::mob::has_ridden_equine_lift() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(distance);
    code::OK
}

pub fn commit_equine_lift(lift: Option<f64>) {
    if let Some(distance) = lift {
        let _ = pumpkin_core::entity::mob::install_ridden_equine_lift(distance);
    }
}

pub static MOB_DEATH_RULES: abi::MobDeathRulesV1 = abi::MobDeathRulesV1 {
    size: size_of::<abi::MobDeathRulesV1>(),
    vexes_die_with_owner,
    guaranteed_villager_infection,
};

#[derive(Default)]
pub struct MobDeathRules {
    vexes_die_with_owner: bool,
    guaranteed_villager_infection: bool,
}

const unsafe extern "C" fn vexes_die_with_owner(reg: Reg) {
    // SAFETY: the mod owns this live registration.
    unsafe { native::staging(reg) }
        .mob_death_rules
        .vexes_die_with_owner = true;
}

const unsafe extern "C" fn guaranteed_villager_infection(reg: Reg) {
    // SAFETY: the mod owns this live registration.
    unsafe { native::staging(reg) }
        .mob_death_rules
        .guaranteed_villager_infection = true;
}

impl MobDeathRules {
    pub fn commit(self) {
        if self.vexes_die_with_owner {
            pumpkin_core::entity::mob::vex::enable_death_with_owner();
        }
        if self.guaranteed_villager_infection {
            pumpkin_core::entity::mob::zombie::enable_guaranteed_infection();
        }
    }
}

pub static SLIME_SPLITS: abi::SlimeSplitsV1 = abi::SlimeSplitsV1 {
    size: size_of::<abi::SlimeSplitsV1>(),
    magma_on: stage_magma_split,
};

pub static REGISTERED_SLIME_SPLITS: abi::SlimeSplitsV2 = abi::SlimeSplitsV2 {
    size: size_of::<abi::SlimeSplitsV2>(),
    magma_on: stage_magma_split,
    registered_child: mobs::spawn_registered_slime_child,
};

static MAGMA_SPLITS: native::HookList<DamageType> = native::HookList::new();

unsafe extern "C" fn stage_magma_split(reg: Reg, damage: Str) -> i32 {
    if damage.len == 0 || damage.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and id are borrowed for this call.
    let (staging, bytes) = unsafe { (native::staging(reg), damage.bytes()) };
    let Some(damage) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|key| key.strip_prefix("minecraft:"))
        .and_then(DamageType::from_name)
    else {
        return code::INVALID_DEFINITION;
    };
    staging.magma_splits.push(damage);
    code::OK
}

pub fn register_magma_splits(damages: Vec<DamageType>) {
    if damages.is_empty() {
        return;
    }
    for damage in damages {
        MAGMA_SPLITS.push(damage);
    }
    let _ = pumpkin_core::entity::mob::slime::install_magma_split_hook(|entity, damage| {
        MAGMA_SPLITS
            .snapshot()
            .is_some_and(|types| types.contains(&damage))
            && mobs::registered_native_kind(entity).is_none()
    });
}

pub static LIVING_FALLS: abi::LivingFallsV1 = abi::LivingFallsV1 {
    size: size_of::<abi::LivingFallsV1>(),
    register: stage_living_fall,
};

static FALL_CALLBACKS: native::HookList<abi::LivingFallFn> = native::HookList::new();

unsafe extern "C" fn stage_living_fall(reg: Reg, callback: abi::LivingFallFn) -> i32 {
    // SAFETY: the registration belongs to this mod's register call.
    let slot = &mut unsafe { native::staging(reg) }.living_fall;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register_living_fall(callback: Option<abi::LivingFallFn>) {
    if let Some(callback) = callback {
        FALL_CALLBACKS.push(callback);
        let _ = pumpkin_core::entity::living::install_living_fall_hook(living_fall);
    }
}

fn living_fall(base: &dyn EntityBase, distance: f64) -> f64 {
    let Some(callbacks) = FALL_CALLBACKS.snapshot() else {
        return distance;
    };
    let entity = base.get_entity();
    let kind =
        mobs::registered_kind(base).unwrap_or_else(|| crate::content::carrier_registry_id(base));
    let velocity = entity.velocity.load();
    let mut fall = abi::LivingFall {
        distance,
        velocity_y: velocity.y,
    };
    for callback in callbacks.iter() {
        // SAFETY: the id is borrowed synchronously and the fall state is passed by value.
        let next = unsafe { callback(abi::Str::new(kind.as_bytes()), fall) };
        if next.distance.is_finite() && next.distance >= 0.0 && next.velocity_y.is_finite() {
            fall = next;
        }
    }
    if fall.velocity_y.to_bits() != velocity.y.to_bits() {
        entity
            .velocity
            .store(Vector3::new(velocity.x, fall.velocity_y, velocity.z));
    }
    fall.distance
}

pub static TARGET_VETO: abi::MobTargetVetoV1 = abi::MobTargetVetoV1 {
    size: size_of::<abi::MobTargetVetoV1>(),
    register: stage_target_veto,
    register_active_filter: stage_active_filter,
};

unsafe extern "C" fn stage_active_filter(
    reg: Reg,
    kind: Str,
    callback: abi::TargetVetoCallback,
) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.active_target_filter.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.active_target_filter = Some(callback);
    code::OK
}

static TARGET_VETO_CALLBACKS: native::HookList<abi::TargetVetoCallback> = native::HookList::new();

unsafe extern "C" fn stage_target_veto(reg: Reg, callback: abi::TargetVetoCallback) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { native::staging(reg) };
    if staging.target_veto.is_some() {
        return code::DUPLICATE_ID;
    }
    staging.target_veto = Some(callback);
    code::OK
}

pub fn register_target_veto(callback: Option<abi::TargetVetoCallback>) {
    if let Some(callback) = callback {
        TARGET_VETO_CALLBACKS.push(callback);
        let _ = pumpkin_core::entity::mob::install_local_target_veto_hook(target_veto);
    }
}

fn target_veto(mob: &dyn Mob, candidate: &dyn EntityBase, reason: TargetReason) -> bool {
    let Some(callbacks) = TARGET_VETO_CALLBACKS.snapshot() else {
        return true;
    };
    filter_target(callbacks.iter().copied(), mob, candidate, reason)
}

use pumpkin_core::plugin::api::events::entity::entity_target::TargetReason;

fn filter_target(
    callbacks: impl IntoIterator<Item = abi::TargetVetoCallback>,
    mob: &dyn Mob,
    candidate: &dyn EntityBase,
    reason: TargetReason,
) -> bool {
    use abi::target_reason as r;
    use pumpkin_core::plugin::api::events::entity::entity_target::TargetReason as R;
    let reason = match reason {
        R::ClosestPlayer => r::CLOSEST_PLAYER,
        R::ClosestEntity => r::CLOSEST_ENTITY,
        R::RandomTarget => r::RANDOM_TARGET,
        R::TargetAttackedEntity => r::RETALIATION,
        R::TargetAttackedNearbyEntity => r::ALLY_RETALIATION,
        R::TargetAttackedOwner => r::OWNER_DEFENSE,
        R::OwnerAttackedTarget => r::OWNER_ATTACK,
        R::PigZombieTarget => r::PIGLIN_ALERT,
        R::Angry => r::ANGRY,
        R::ForgotTarget | R::Fleeing | R::Unknown => r::UNKNOWN,
    };
    let world = mob.get_entity().world.load_full();
    let base: &dyn EntityBase = mob;
    callbacks.into_iter().all(|callback| {
        // SAFETY: the world and entities remain borrowed throughout the callback.
        unsafe {
            callback(
                ptr::from_ref(world.as_ref()).cast(),
                ptr::from_ref(&base).cast(),
                ptr::from_ref(&candidate).cast(),
                reason,
            )
        }
    })
}

use abi::native_goal_kind as native_goal;

thread_local! {
    static SPAWN_MOB: Cell<*const pumpkin_core::entity::Entity> = const { Cell::new(ptr::null()) };
}

pub fn with_spawn_mob<T>(base: &dyn EntityBase, callback: impl FnOnce() -> T) -> T {
    let previous = SPAWN_MOB.replace(ptr::from_ref(base.get_entity()));
    let result = callback();
    SPAWN_MOB.set(previous);
    result
}

fn is_spawn_mob(base: &dyn EntityBase) -> bool {
    ptr::eq(SPAWN_MOB.get(), base.get_entity())
}
use pumpkin_core::entity::ai::{
    goal::{
        active_target::ActiveTargetGoal, escape_danger::EscapeDangerGoal,
        follow_parent::FollowParentGoal, leap_at_target::LeapAtTargetGoal,
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        melee_attack::MeleeAttackGoal, move_towards_restriction::MoveTowardsRestrictionGoal,
        open_door::OpenDoorGoal, random_swimming::RandomSwimmingGoal,
        ranged_crossbow_attack::RangedCrossbowAttackGoal, revenge::RevengeGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal, zombie_attack::ZombieAttackGoal,
    },
    target_match::TargetMatch,
};

#[allow(clippy::too_many_lines)]
unsafe extern "C" fn add_native_goal(
    raw: EntityRef,
    kind: u32,
    priority: u8,
    speed: f64,
    target_type: Str,
) -> bool {
    // SAFETY: the callback lends the mob and target type string.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return false;
    };
    if !is_spawn_mob(mob) && mobs::registered_kind(mob).is_none() {
        return false;
    }
    let me = mob.get_mob_entity();
    match kind {
        native_goal::RANGED_CROSSBOW_ATTACK => {
            if !speed.is_finite() || speed <= 0.0 || speed > f64::from(f32::MAX) {
                return false;
            }
            me.add_goal(priority, RangedCrossbowAttackGoal::new(1.0, speed as f32));
        }
        native_goal::SWIM => me.add_goal(priority, SwimGoal::default()),
        native_goal::LOOK_AROUND => me.add_goal(priority, RandomLookAroundGoal::default()),
        native_goal::OPEN_DOOR => me.add_goal(priority, OpenDoorGoal::new(true)),
        native_goal::LOOK_AT_ENTITY => {
            if !speed.is_finite() || speed <= 0.0 || speed > f64::from(f32::MAX) {
                return false;
            }
            // SAFETY: the target type string is borrowed for the call.
            let name = unsafe { target_type.str() };
            let Some(kind) = pumpkin_data::entity::EntityType::from_name(
                name.strip_prefix("minecraft:").unwrap_or(name),
            ) else {
                return false;
            };
            let native = mob.get_entity();
            let world = native.world.load();
            let Some(entity) = world.get_entity_by_id(native.entity_id) else {
                return false;
            };
            me.add_goal(
                priority,
                LookAtEntityGoal::matching_entity(
                    Arc::downgrade(&entity),
                    TargetMatch::Type(kind),
                    speed as f32,
                    0.02,
                    false,
                ),
            );
        }
        native_goal::MELEE_ATTACK
        | native_goal::WANDER
        | native_goal::WATER_AVOIDING_WANDER
        | native_goal::LEAP_AT_TARGET
        | native_goal::ESCAPE_DANGER
        | native_goal::FOLLOW_PARENT
        | native_goal::RANDOM_SWIMMING
        | native_goal::MOVE_TOWARDS_RESTRICTION
        | native_goal::ZOMBIE_ATTACK => {
            if !speed.is_finite() || speed <= 0.0 || speed > f64::from(f32::MAX) {
                return false;
            }
            match kind {
                native_goal::MELEE_ATTACK => {
                    me.add_goal(priority, MeleeAttackGoal::new(speed, false));
                }
                native_goal::WANDER => me.add_goal(priority, WanderAroundGoal::new(speed)),
                native_goal::WATER_AVOIDING_WANDER => {
                    me.add_goal(priority, WanderAroundGoal::water_avoiding(speed));
                }
                native_goal::LEAP_AT_TARGET => {
                    me.add_goal(priority, LeapAtTargetGoal::new(speed as f32));
                }
                native_goal::ESCAPE_DANGER => me
                    .goals_selector
                    .add_goal(priority, EscapeDangerGoal::new(speed)),
                native_goal::FOLLOW_PARENT => me.add_goal(priority, FollowParentGoal::new(speed)),
                native_goal::RANDOM_SWIMMING => {
                    me.add_goal(priority, RandomSwimmingGoal::new(speed, 40));
                }
                native_goal::MOVE_TOWARDS_RESTRICTION => {
                    me.add_goal(priority, MoveTowardsRestrictionGoal::new(speed));
                }
                native_goal::ZOMBIE_ATTACK => me
                    .goals_selector
                    .add_goal(priority, ZombieAttackGoal::new(speed, false)),
                _ => return false,
            }
        }
        native_goal::REVENGE => me.add_target_goal(priority, RevengeGoal::new(true)),
        native_goal::ACTIVE_TARGET => {
            // SAFETY: the target type string is borrowed for the call.
            let Some(goal) = native_active_target(mob, unsafe { target_type.str() }) else {
                return false;
            };
            me.target_selector.add_goal(priority, goal);
        }
        _ => return false,
    }
    true
}

fn native_active_target(mob: &dyn Mob, name: &str) -> Option<Box<ActiveTargetGoal>> {
    let (filter, logical_target) = if name.is_empty() {
        (TargetMatch::Any, None)
    } else if let Some((kind, carrier)) = mobs::target_carrier(name) {
        (TargetMatch::Type(carrier), Some(kind))
    } else {
        let kind = pumpkin_data::entity::EntityType::from_name(
            name.strip_prefix("minecraft:").unwrap_or(name),
        )?;
        (TargetMatch::Type(kind), None)
    };
    let callback = mobs::registered_kind(mob)
        .and_then(|kind| types().get(kind).and_then(|ai| ai.active_target_filter));
    let mut goal = ActiveTargetGoal::with_default(mob.get_mob_entity(), filter, true);
    if logical_target.is_some() || callback.is_some() {
        goal = goal.filtering(move |mob, candidate, reason| {
            logical_target.is_none_or(|kind| mobs::registered_kind(candidate) == Some(kind))
                && callback.is_none_or(|callback| filter_target([callback], mob, candidate, reason))
        });
    }
    Some(goal)
}

unsafe extern "C" fn remove_native_goal(raw: EntityRef, kind: u32, priority: i32) -> usize {
    // SAFETY: the callback lends the mob.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return 0;
    };
    if mobs::registered_kind(mob).is_none() {
        return 0;
    }
    let priority = match priority {
        -1 => None,
        value => match u8::try_from(value) {
            Ok(value) => Some(value),
            Err(_) => return 0,
        },
    };
    let me = mob.get_mob_entity();
    match kind {
        native_goal::SWIM => me
            .goals_selector
            .remove_native_goal::<SwimGoal>(mob, priority),
        native_goal::MELEE_ATTACK => me
            .goals_selector
            .remove_native_goal::<MeleeAttackGoal>(mob, priority),
        native_goal::WANDER | native_goal::WATER_AVOIDING_WANDER => {
            me.goals_selector
                .remove_native_goal::<WanderAroundGoal>(mob, priority)
        }
        native_goal::LOOK_AROUND => me
            .goals_selector
            .remove_native_goal::<RandomLookAroundGoal>(mob, priority),
        native_goal::OPEN_DOOR => me
            .goals_selector
            .remove_native_goal::<OpenDoorGoal>(mob, priority),
        native_goal::LOOK_AT_ENTITY => me
            .goals_selector
            .remove_native_goal::<LookAtEntityGoal>(mob, priority),
        native_goal::LEAP_AT_TARGET => me
            .goals_selector
            .remove_native_goal::<LeapAtTargetGoal>(mob, priority),
        native_goal::REVENGE => me
            .target_selector
            .remove_native_goal::<RevengeGoal>(mob, priority),
        native_goal::ACTIVE_TARGET => me
            .target_selector
            .remove_native_goal::<ActiveTargetGoal>(mob, priority),
        native_goal::ESCAPE_DANGER => me
            .goals_selector
            .remove_native_goal::<EscapeDangerGoal>(mob, priority),
        native_goal::FOLLOW_PARENT => me
            .goals_selector
            .remove_native_goal::<FollowParentGoal>(mob, priority),
        native_goal::RANDOM_SWIMMING => me
            .goals_selector
            .remove_native_goal::<RandomSwimmingGoal>(mob, priority),
        native_goal::MOVE_TOWARDS_RESTRICTION => me
            .goals_selector
            .remove_native_goal::<MoveTowardsRestrictionGoal>(mob, priority),
        native_goal::ZOMBIE_ATTACK => me
            .goals_selector
            .remove_native_goal::<ZombieAttackGoal>(mob, priority),
        _ => 0,
    }
}

unsafe extern "C" fn clear_native_goals(raw: EntityRef, targets: bool) -> usize {
    // SAFETY: the callback lends the mob.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return 0;
    };
    if mobs::registered_kind(mob).is_none() {
        return 0;
    }
    let me = mob.get_mob_entity();
    let selector = if targets {
        &me.target_selector
    } else {
        &me.goals_selector
    };
    selector.clear_native_goals(mob)
}

unsafe extern "C" fn set_managed_target(raw_world: WorldRef, raw: EntityRef, id: i32) -> bool {
    // SAFETY: the world and mob are borrowed for this call.
    let (Some(world), Some(mob)) = (unsafe { world(raw_world) }, unsafe { mob(raw) }) else {
        return false;
    };
    if mobs::registered_kind(mob).is_none()
        || !std::ptr::eq(world, mob.get_entity().world.load().as_ref())
    {
        return false;
    }
    let target = match id {
        -1 => None,
        id if id >= 0 && id != mob.get_entity().entity_id => {
            let Some(target) = world.get_entity_by_id(id) else {
                return false;
            };
            let Some(valid) = mob.as_valid_target(Some(target)) else {
                return false;
            };
            Some(valid)
        }
        _ => return false,
    };
    mob.set_mob_target(
        target,
        pumpkin_core::plugin::api::events::entity::entity_target::TargetReason::Unknown,
    )
}

unsafe extern "C" fn on_target_changed(
    reg: Reg,
    kind: Str,
    callback: abi::TargetChangedCallback,
) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.target_changed.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.target_changed = Some(callback);
    code::OK
}

unsafe extern "C" fn target_predicates(raw: EntityRef, id: i32) -> u32 {
    use abi::native_target_predicate as flag;
    // SAFETY: the callback lends the mob.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return 0;
    };
    if id < 0 || id == mob.get_entity().entity_id {
        return 0;
    }
    let world = mob.get_entity().world.load_full();
    let Some(candidate) = world.get_entity_by_id(id) else {
        return 0;
    };
    let target = candidate.get_entity();
    if !candidate
        .get_living_entity()
        .is_some_and(pumpkin_core::entity::living::LivingEntity::is_alive)
    {
        return 0;
    }
    let mut result = flag::VALID;
    if mob.as_valid_target(Some(candidate.clone())).is_some() {
        result |= flag::CAN_ATTACK;
    }
    if mob.is_in_attack_range(candidate.as_ref()) {
        result |= flag::IN_MELEE_RANGE;
    }
    if mob
        .get_mob_entity()
        .is_in_position_target_range_pos(&target.block_pos.load())
    {
        result |= flag::WITHIN_HOME;
    }
    if target.invisible.load(std::sync::atomic::Ordering::Relaxed) {
        result |= flag::INVISIBLE;
    }
    if mob
        .as_neutral()
        .is_some_and(|neutral| neutral.is_angry_at(candidate.as_ref(), &world))
    {
        result |= flag::ANGRY_AT;
    }
    if mob.has_line_of_sight(target) {
        result |= flag::LINE_OF_SIGHT;
    }
    result
}

pub fn target_changed(
    mob: &pumpkin_core::entity::mob::MobEntity,
    old: Option<i32>,
    new: Option<i32>,
) {
    let native = &mob.living_entity.entity;
    let Some(callback) = mobs::registered_native_kind(native)
        .and_then(|kind| types().get(kind).and_then(|ai| ai.target_changed))
    else {
        return;
    };
    let world = native.world.load_full();
    let Some(entity) = world.get_entity_by_id(native.entity_id) else {
        return;
    };
    let base = entity.as_ref();
    // SAFETY: both references remain live throughout the synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&base).cast(),
            old.unwrap_or(-1),
            new.unwrap_or(-1),
        );
    }
}

thread_local! {
    static DAMAGE_SOURCE: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    static INCOMING_DAMAGE: Cell<Option<f32>> = const { Cell::new(None) };
    static HIT_REGION: Cell<Option<(i32, usize)>> = const { Cell::new(None) };
}

/// Scope the damage source to a synchronous hurt callback, restoring any enclosing hit.
pub fn with_damage_source<T>(event: &EntityDamageEvent, callback: impl FnOnce() -> T) -> T {
    struct Restore(Option<(i32, i32)>, Option<f32>, Option<(i32, usize)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DAMAGE_SOURCE.set(self.0);
            INCOMING_DAMAGE.set(self.1);
            HIT_REGION.set(self.2);
        }
    }
    let _restore = Restore(
        DAMAGE_SOURCE.replace(Some((
            event.causing_entity_id.unwrap_or(-1),
            event.direct_entity_id.unwrap_or(-1),
        ))),
        INCOMING_DAMAGE.replace(None),
        HIT_REGION.replace(event.hit_region.map(|region| (event.entity_id, region))),
    );
    callback()
}

#[tokio::test]
async fn observed_damage_keeps_exact_nested_direct_and_causing_ids() -> std::io::Result<()> {
    use pumpkin_config::world::LevelConfig;
    use pumpkin_core::world::World;
    use pumpkin_data::dimension::Dimension;
    use pumpkin_util::world_seed::Seed;
    use pumpkin_world::{level::Level, world_info::LevelData};

    let folder = tempfile::tempdir()?;
    let dimension = Dimension::OVERWORLD;
    let level = Level::from_root_folder(
        &LevelConfig::default(),
        folder.path().to_owned(),
        0,
        dimension.clone(),
    )?;
    let world = World::load(
        level,
        Arc::new(arc_swap::ArcSwap::from_pointee(LevelData::default(Seed(0)))),
        dimension,
        Arc::default(),
        std::sync::Weak::new(),
    );
    assert_eq!(DAMAGE_SOURCE.get(), None);
    let direct_hit = EntityDamageEvent::new(Arc::clone(&world), 10, DamageType::PLAYER_ATTACK, 1.0)
        .with_source(Some(11), Some(11));
    let indirect_hit = EntityDamageEvent::new(Arc::clone(&world), 12, DamageType::ARROW, 1.0)
        .with_source(Some(13), Some(14));
    let source_free =
        EntityDamageEvent::new(world, 15, DamageType::GENERIC, 1.0).with_source(None, None);
    with_damage_source(&direct_hit, || {
        assert_eq!(DAMAGE_SOURCE.get(), Some((11, 11)));
        with_damage_source(&indirect_hit, || {
            assert_eq!(DAMAGE_SOURCE.get(), Some((13, 14)));
            with_damage_source(&source_free, || {
                assert_eq!(DAMAGE_SOURCE.get(), Some((-1, -1)));
            });
            assert_eq!(DAMAGE_SOURCE.get(), Some((13, 14)));
        });
        assert_eq!(DAMAGE_SOURCE.get(), Some((11, 11)));
    });
    assert_eq!(DAMAGE_SOURCE.get(), None);
    Ok(())
}

pub unsafe extern "C" fn incoming_hit_region(raw: EntityRef) -> i32 {
    // SAFETY: the hit callback lends its current entity reference.
    let Some(base) = (unsafe { entity(raw) }) else {
        return -1;
    };
    HIT_REGION
        .get()
        .filter(|(id, _)| *id == base.get_entity().entity_id)
        .and_then(|(_, region)| i32::try_from(region).ok())
        .unwrap_or(-1)
}

pub unsafe extern "C" fn set_incoming_damage(amount: f32) -> bool {
    if !amount.is_finite() || amount < 0.0 || INCOMING_DAMAGE.get().is_none() {
        return false;
    }
    INCOMING_DAMAGE.set(Some(amount));
    true
}

unsafe extern "C" fn damage_source(causing: *mut i32, direct: *mut i32) -> bool {
    let source = DAMAGE_SOURCE.get();
    let (causing_id, direct_id) = source.unwrap_or((-1, -1));
    // SAFETY: non-null output pointers are writable for the call.
    if let Some(out) = unsafe { causing.as_mut() } {
        *out = causing_id;
    }
    // SAFETY: a non-null direct output pointer is writable for the call.
    if let Some(out) = unsafe { direct.as_mut() } {
        *out = direct_id;
    }
    source.is_some()
}

#[derive(Clone, Copy)]
enum Handler<T> {
    Shared(abi::GoalCallback),
    Stateful(T),
}

#[derive(Clone, Copy)]
struct StagedGoal {
    key: u64,
    priority: u8,
    controls: u32,
    handler: Handler<abi::GoalFactory>,
}

impl StagedGoal {
    fn instantiate(self) -> Option<Box<ModGoal>> {
        let handler = match self.handler {
            Handler::Shared(callback) => Handler::Shared(callback),
            Handler::Stateful(factory) => Handler::Stateful(stateful::Instance::new(factory)?),
        };
        Some(Box::new(ModGoal {
            key: self.key,
            controls: self.controls,
            handler,
        }))
    }
}

#[derive(Clone, Copy)]
enum Swimming {
    Smooth(abi::SmoothSwimming),
    Aquatic {
        speed: f32,
        yaw_limit: f32,
        lava: bool,
    },
}

/// The AI a mod stages for one mob type.
#[derive(Default)]
pub struct TypeAi {
    replace: bool,
    goals: Vec<StagedGoal>,
    navigation: Vec<NavigationGoal>,
    native: Vec<(u8, registered::Native)>,
    navigator: Option<abi::MobNavigator>,
    swimming: Option<Swimming>,
    vanilla_tempt: Vec<VanillaTempt>,
    vanilla_avoid: Vec<VanillaAvoid>,
    vanilla_targets: Vec<VanillaTarget>,
    breeding: Option<breeding::Mode>,
    hurt: Option<abi::HurtCallback>,
    hurt_final: Option<abi::HurtFinalCallback>,
    damage_accepted: Option<abi::DamageAcceptedFn>,
    damage_observed: Option<abi::DamageObservedFn>,
    incoming_damage_observer: Option<abi::DamageObservedFn>,
    damage_rejected: Option<abi::DamageRejectedFn>,
    heal: Option<abi::HealCallback>,
    armor_wear: Option<abi::ArmorWearCallback>,
    target_changed: Option<abi::TargetChangedCallback>,
    active_target_filter: Option<abi::TargetVetoCallback>,
    use_mob: Option<abi::UseMobFn>,
    death: Option<abi::MobDeathFn>,
    kill: Option<abi::MobKillFn>,
    death_tick: Option<abi::MobDeathTickFn>,
    death_drops: Option<abi::MobDeathDropsFn>,
    merchant_close: Option<abi::MerchantCloseFn>,
}

#[derive(Clone)]
struct VanillaAvoid {
    avoid_kind: String,
    priority: u8,
    target_selector: bool,
    distance: f64,
    slow_speed: f64,
    fast_speed: f64,
}

unsafe extern "C" fn add_vanilla_avoid(reg: Reg, def: *const abi::VanillaAvoidDefinition) -> i32 {
    // SAFETY: the registration and definition are borrowed for this call.
    let (staging, Some(def)) = (unsafe { native::staging(reg) }, unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: both strings are borrowed by the caller's definition.
    let (kind, avoid_kind) = unsafe { (def.kind.str(), def.avoid_kind.str()) };
    let Some(kind) = vanilla_tempt_kind(kind, def.slow_speed) else {
        return code::INVALID_DEFINITION;
    };
    if !def.distance.is_finite()
        || !(0.0..=128.0).contains(&def.distance)
        || def.distance == 0.0
        || !def.fast_speed.is_finite()
        || def.fast_speed <= 0.0
        || !mobs::known(&staging.mobs, avoid_kind)
    {
        return code::INVALID_DEFINITION;
    }
    staging
        .mob_ai
        .entry(kind.registry_key().to_owned())
        .or_default()
        .vanilla_avoid
        .push(VanillaAvoid {
            avoid_kind: avoid_kind.to_owned(),
            priority: def.priority,
            target_selector: def.target_selector,
            distance: def.distance,
            slow_speed: def.slow_speed,
            fast_speed: def.fast_speed,
        });
    code::OK
}

#[derive(Clone)]
struct VanillaTarget {
    target_kind: String,
    check_interval: u16,
    priority: u8,
    check_visibility: bool,
    check_can_navigate: bool,
    untamed_only: bool,
}

impl VanillaTarget {
    fn goal(self, mob: &dyn Mob) -> Option<Box<ActiveTargetGoal>> {
        use pumpkin_core::entity::ai::goal::active_target::TargetCondition;

        let (kind, carrier) = mobs::target_carrier(&self.target_kind)?;
        let goal = ActiveTargetGoal::new(
            mob.get_mob_entity(),
            TargetMatch::Type(carrier),
            i32::from(self.check_interval),
            self.check_visibility,
            self.check_can_navigate,
            Some(move |candidate: &LivingEntity, _: &World| {
                mobs::registered_native_kind(&candidate.entity) == Some(kind)
            }),
        );
        let condition = if self.untamed_only {
            TargetCondition::Untamed
        } else {
            TargetCondition::Always
        };
        Some(Box::new(goal).when(condition))
    }
}

unsafe extern "C" fn add_vanilla_target(reg: Reg, def: *const abi::VanillaTargetDefinition) -> i32 {
    // SAFETY: the registration and definition are live during this call.
    let (staging, Some(def)) = (unsafe { native::staging(reg) }, unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: both string slices are borrowed from the caller's definition.
    let (kind, target_kind) = unsafe { (def.kind.str(), def.target_kind.str()) };
    let Some(kind) = kind
        .strip_prefix("minecraft:")
        .and_then(EntityType::from_name)
        .filter(|kind| kind.mob)
    else {
        return code::INVALID_DEFINITION;
    };
    if !mobs::known(&staging.mobs, target_kind) {
        return code::INVALID_DEFINITION;
    }
    staging
        .mob_ai
        .entry(kind.registry_key().to_owned())
        .or_default()
        .vanilla_targets
        .push(VanillaTarget {
            target_kind: target_kind.to_owned(),
            check_interval: def.check_interval,
            priority: def.priority,
            check_visibility: def.check_visibility,
            check_can_navigate: def.check_can_navigate,
            untamed_only: def.untamed_only,
        });
    code::OK
}

/// Take a snapshot for a console query outside the selector tick.
pub fn running_goals(mob: &dyn Mob) -> String {
    use pumpkin_core::entity::ai::goal::try_find_water::TryFindWaterGoal;

    let me = mob.get_mob_entity();
    let goals = &me.goals_selector;
    let targets = &me.target_selector;
    let mut active = Vec::new();
    for (name, running) in [
        ("find_water", goals.is_running::<TryFindWaterGoal>()),
        ("swim", goals.is_running::<SwimGoal>()),
        ("random_swimming", goals.is_running::<RandomSwimmingGoal>()),
        ("wander", goals.is_running::<WanderAroundGoal>()),
        ("follow_parent", goals.is_running::<FollowParentGoal>()),
        ("breed", goals.is_running::<BreedGoal>()),
        ("tempt", goals.is_running::<TemptGoal>()),
        ("panic", goals.is_running::<EscapeDangerGoal>()),
        ("baby_panic", goals.is_running::<BabyEscapeDanger>()),
        ("melee", goals.is_running::<MeleeAttackGoal>()),
        ("look_at", goals.is_running::<LookAtEntityGoal>()),
        ("look_around", goals.is_running::<RandomLookAroundGoal>()),
        ("target", targets.is_running::<ActiveTargetGoal>()),
        ("revenge", targets.is_running::<RevengeGoal>()),
    ] {
        if running {
            active.push(name.to_owned());
        }
    }
    for selector in [goals, targets] {
        for (key, _, running, _) in selector.debug_goals() {
            if running {
                active.push(format!("custom:{key}"));
            }
        }
    }
    active.join(",")
}

/// Age gates admission only. Growing up during a route does not interrupt it.
struct BabyEscapeDanger(EscapeDangerGoal);

impl Goal for BabyEscapeDanger {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        mob.get_entity()
            .age
            .load(std::sync::atomic::Ordering::Relaxed)
            < 0
            && self.0.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.0.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.0.start(mob);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.0.tick(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.0.stop(mob);
    }

    fn controls(&self) -> Controls {
        self.0.controls()
    }

    fn tick_reach(&self, mob: &dyn Mob, running: bool) -> Option<GoalReach> {
        self.0.tick_reach(mob, running)
    }
}

#[derive(Clone, Copy)]
struct NavigationGoal {
    kind: u32,
    priority: u8,
    speed: f64,
    interval: Option<i32>,
}

impl NavigationGoal {
    fn valid(self) -> bool {
        self.speed.is_finite()
            && self.speed > 0.0
            && match (self.kind, self.interval) {
                (native_goal::RANDOM_SWIMMING | native_goal::WANDER, Some(interval)) => {
                    interval > 0
                }
                (
                    native_goal::ESCAPE_DANGER
                    | native_goal::BABY_ESCAPE_DANGER
                    | native_goal::WANDER
                    | native_goal::WATER_AVOIDING_WANDER
                    | native_goal::FOLLOW_PARENT
                    | native_goal::MOVE_TOWARDS_RESTRICTION
                    | native_goal::OPEN_DOOR,
                    None,
                ) => true,
                _ => false,
            }
    }

    fn install(
        self,
        selector: &pumpkin_core::entity::ai::goal::goal_selector::GoalSelector,
    ) -> bool {
        if !self.valid() {
            return false;
        }
        match self.kind {
            native_goal::ESCAPE_DANGER => {
                selector.add_goal(self.priority, EscapeDangerGoal::new(self.speed));
            }
            native_goal::BABY_ESCAPE_DANGER => {
                let goal = BabyEscapeDanger(*EscapeDangerGoal::new(self.speed));
                selector.add_goal(self.priority, Box::new(goal));
            }
            native_goal::WANDER => {
                let goal = self.interval.map_or_else(
                    || WanderAroundGoal::new(self.speed),
                    |interval| WanderAroundGoal::with_interval(self.speed, interval),
                );
                selector.add_goal(self.priority, Box::new(goal));
            }
            native_goal::WATER_AVOIDING_WANDER => {
                selector.add_goal(
                    self.priority,
                    Box::new(WanderAroundGoal::water_avoiding(self.speed)),
                );
            }
            native_goal::FOLLOW_PARENT => {
                selector.add_goal(self.priority, Box::new(FollowParentGoal::new(self.speed)));
            }
            native_goal::MOVE_TOWARDS_RESTRICTION => {
                selector.add_goal(
                    self.priority,
                    Box::new(MoveTowardsRestrictionGoal::new(self.speed)),
                );
            }
            native_goal::OPEN_DOOR => {
                selector.add_goal(self.priority, Box::new(OpenDoorGoal::new(true)));
            }
            native_goal::RANDOM_SWIMMING => {
                let Some(interval) = self.interval else {
                    return false;
                };
                selector.add_goal(
                    self.priority,
                    Box::new(RandomSwimmingGoal::new(self.speed, interval)),
                );
            }
            _ => return false,
        }
        true
    }
}

struct VanillaTempt {
    ingredients: Vec<String>,
    priority: u8,
    speed: f64,
    can_scare: bool,
    items: Option<&'static [&'static Item]>,
}

unsafe extern "C" fn add_vanilla_goal(reg: Reg, def: *const abi::GoalDefinition) -> i32 {
    // SAFETY: the definition and kind are borrowed for the call.
    let Some(def) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the definition borrows the kind string for this call.
    let Some(kind) = (unsafe { def.kind.str() })
        .strip_prefix("minecraft:")
        .and_then(EntityType::from_name)
        .filter(|kind| kind.mob)
    else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: registration is live for this call.
    let ai = unsafe { native::staging(reg) }
        .mob_ai
        .entry(kind.registry_key().to_owned())
        .or_default();
    ai.goals.push(StagedGoal {
        key: def.key,
        priority: u8::try_from(def.priority).unwrap_or(u8::MAX),
        controls: def.controls,
        handler: Handler::Shared(def.callback),
    });
    code::OK
}

unsafe extern "C" fn add_spawn_goal(raw: EntityRef, def: *const abi::GoalDefinition) -> bool {
    // SAFETY: the callback lends the mob and definition for this call.
    let (Some(mob), Some(def)) = (unsafe { mob(raw) }, unsafe { def.as_ref() }) else {
        return false;
    };
    if !is_spawn_mob(mob) {
        return false;
    }
    // SAFETY: the definition borrows its type name for this call.
    if unsafe { def.kind.str() }.strip_prefix("minecraft:")
        != Some(mob.get_entity().entity_type.registry_key())
    {
        return false;
    }
    let me = mob.get_mob_entity();
    let goal = StagedGoal {
        key: def.key,
        priority: u8::try_from(def.priority).unwrap_or(u8::MAX),
        controls: def.controls,
        handler: Handler::Shared(def.callback),
    };
    let selector = if goal.controls & goal_control::TARGET == 0 {
        &me.goals_selector
    } else {
        &me.target_selector
    };
    let Some(instance) = goal.instantiate() else {
        return false;
    };
    selector.add_managed_goal_before_native(goal.priority, instance);
    true
}

impl TypeAi {
    fn temptations(&mut self) -> Vec<(u8, TemptGoal)> {
        self.vanilla_tempt
            .iter_mut()
            .filter_map(|tempt| Some((tempt.priority, tempt.goal()?)))
            .collect()
    }
}

impl VanillaTempt {
    fn goal(&mut self) -> Option<TemptGoal> {
        // Resolve once, after the custom item registry is installed. The native goal
        // borrows the ingredient slice for the server's lifetime.
        if self.items.is_none() {
            let items = self
                .ingredients
                .iter()
                .map(|id| Item::from_registry_key(id))
                .collect::<Option<Vec<_>>>()?;
            self.items = Some(items.leak());
        }
        Some(TemptGoal::new(self.speed, self.items?, self.can_scare))
    }
}

fn vanilla_tempt_kind(kind: &str, speed: f64) -> Option<&'static EntityType> {
    let kind = EntityType::from_name(kind.strip_prefix("minecraft:")?)?;
    (kind.mob && speed.is_finite() && speed > 0.0).then_some(kind)
}

unsafe extern "C" fn add_vanilla_tempt(
    reg: Reg,
    kind: Str,
    item: Str,
    priority: u8,
    speed: f64,
    can_scare: bool,
) -> i32 {
    // SAFETY: the registration and strings are borrowed for this call.
    let (staging, kind, item) = unsafe { (native::staging(reg), kind.str(), item.str()) };
    let logical = mobs::known(&staging.mobs, kind);
    let key = if logical && speed.is_finite() && speed > 0.0 {
        kind
    } else if let Some(native) = vanilla_tempt_kind(kind, speed) {
        native.registry_key()
    } else {
        return code::INVALID_DEFINITION;
    };
    if !crate::content::known_item(staging, item) {
        return code::INVALID_DEFINITION;
    }
    let ai = staging.mob_ai.entry(key.to_owned()).or_default();
    // One ingredient list keeps all the foods in the same nearest-player search.
    if logical
        && let Some(goal) = ai.vanilla_tempt.iter_mut().find(|goal| {
            goal.priority == priority
                && goal.speed.to_bits() == speed.to_bits()
                && goal.can_scare == can_scare
        })
    {
        if !goal.ingredients.iter().any(|id| id == item) {
            goal.ingredients.push(item.to_owned());
        }
        return code::OK;
    }
    ai.vanilla_tempt.push(VanillaTempt {
        ingredients: vec![item.to_owned()],
        priority,
        speed,
        can_scare,
        items: None,
    });
    code::OK
}

static TYPES: RwLock<BTreeMap<String, TypeAi>> = RwLock::new(BTreeMap::new());

fn types() -> RwLockReadGuard<'static, BTreeMap<String, TypeAi>> {
    TYPES.read().unwrap_or_else(PoisonError::into_inner)
}

fn types_mut() -> RwLockWriteGuard<'static, BTreeMap<String, TypeAi>> {
    TYPES.write().unwrap_or_else(PoisonError::into_inner)
}

pub fn has_carrier_breeding(kind: &str) -> bool {
    matches!(
        types().get(kind).and_then(|ai| ai.breeding),
        Some(breeding::Mode::Custom | breeding::Mode::Birth { carrier: true, .. })
    )
}

pub fn has_staged_carrier_breeding(staging: &crate::Staging<'_>, kind: &str) -> bool {
    matches!(
        staging.mob_ai.get(kind).and_then(|ai| ai.breeding),
        Some(breeding::Mode::Custom | breeding::Mode::Birth { carrier: true, .. })
    )
}

/// The staged AI for `kind`, when it names a mod mob type registered or staged by now.
///
/// # Safety
/// `reg` is a live registration and `kind` is borrowed for the call.
unsafe fn staged<'a>(reg: Reg, kind: Str) -> Option<&'a mut TypeAi> {
    // SAFETY: the caller passes a live registration and a borrowed kind.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    if !mobs::known(&staging.mobs, kind) {
        return None;
    }
    Some(staging.mob_ai.entry(kind.to_owned()).or_default())
}

unsafe extern "C" fn add_goal(reg: Reg, def: *const abi::GoalDefinition) -> i32 {
    // SAFETY: the definition is borrowed for the call.
    let Some(def) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: registration is live for the call.
    let Some(ai) = (unsafe { staged(reg, def.kind) }) else {
        return code::INVALID_DEFINITION;
    };
    ai.goals.push(StagedGoal {
        key: def.key,
        priority: u8::try_from(def.priority).unwrap_or(u8::MAX),
        controls: def.controls,
        handler: Handler::Shared(def.callback),
    });
    code::OK
}

unsafe extern "C" fn replace_goals(reg: Reg, kind: Str) -> i32 {
    // SAFETY: registration is live for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    ai.replace = true;
    code::OK
}

unsafe extern "C" fn add_navigation_goal(
    reg: Reg,
    kind: Str,
    goal: u32,
    priority: u8,
    speed: f64,
) -> i32 {
    let navigation = NavigationGoal {
        kind: goal,
        priority,
        speed,
        interval: None,
    };
    // SAFETY: registration and kind are borrowed for this call.
    unsafe { stage_navigation(reg, kind, navigation) }
}

unsafe extern "C" fn add_random_swimming(
    reg: Reg,
    kind: Str,
    priority: u8,
    speed: f64,
    interval: i32,
) -> i32 {
    let navigation = NavigationGoal {
        kind: native_goal::RANDOM_SWIMMING,
        priority,
        speed,
        interval: Some(interval),
    };
    // SAFETY: registration and kind are borrowed for this call.
    unsafe { stage_navigation(reg, kind, navigation) }
}

unsafe fn stage_navigation(reg: Reg, kind: Str, navigation: NavigationGoal) -> i32 {
    if !navigation.valid() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and the kind string are borrowed for this call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    ai.navigation.push(navigation);
    code::OK
}

pub unsafe extern "C" fn add_breeding_goal(reg: Reg, kind: Str, priority: u8, speed: f64) -> i32 {
    // SAFETY: registration and kind are live for the call.
    unsafe { stage_breeding_goal(reg, kind, priority, speed, false) }
}

pub unsafe extern "C" fn add_carrier_breeding_goal(
    reg: Reg,
    kind: Str,
    priority: u8,
    speed: f64,
) -> i32 {
    // SAFETY: registration and kind are live for the call.
    unsafe { stage_breeding_goal(reg, kind, priority, speed, true) }
}

unsafe fn stage_breeding_goal(reg: Reg, kind: Str, priority: u8, speed: f64, carrier: bool) -> i32 {
    if !speed.is_finite() || speed <= 0.0 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and kind are live for the call.
    unsafe {
        breeding::stage(
            reg,
            kind,
            breeding::Mode::Birth {
                priority,
                speed,
                carrier,
            },
        )
    }
}

unsafe extern "C" fn on_hurt(reg: Reg, kind: Str, callback: abi::HurtCallback) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let ai = unsafe {
        if kind.str() == PLAYER_KIND {
            Some(
                native::staging(reg)
                    .mob_ai
                    .entry(PLAYER_KIND.into())
                    .or_default(),
            )
        } else {
            staged(reg, kind)
        }
    };
    let Some(ai) = ai else {
        return code::INVALID_DEFINITION;
    };
    if ai.hurt.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.hurt = Some(callback);
    code::OK
}

unsafe extern "C" fn on_hurt_final(reg: Reg, kind: Str, callback: abi::HurtFinalCallback) -> i32 {
    // SAFETY: registration is live for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.hurt_final.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.hurt_final = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_damage_rejected(
    reg: Reg,
    kind: Str,
    callback: abi::DamageRejectedFn,
) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.damage_rejected.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.damage_rejected = Some(callback);
    code::OK
}

const PLAYER_KIND: &str = "minecraft:player";
static PLAYER_DAMAGE_ACCEPTED: crate::native::HookList<abi::DamageAcceptedFn> =
    crate::native::HookList::new();
static ANY_DAMAGE_ACCEPTED: crate::native::HookList<abi::DamageAcceptedFn> =
    crate::native::HookList::new();
static INCOMING_DAMAGE_OBSERVERS: crate::native::HookList<abi::DamageObservedFn> =
    crate::native::HookList::new();
static PLAYER_HURT: crate::native::HookList<abi::HurtCallback> = crate::native::HookList::new();
static PLAYER_DEATH: Mutex<Vec<abi::MobDeathFn>> = Mutex::new(Vec::new());

pub unsafe extern "C" fn on_damage_accepted(
    reg: Reg,
    kind: Str,
    callback: abi::DamageAcceptedFn,
) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let ai = unsafe {
        let id = kind.str();
        if matches!(id, PLAYER_KIND | "*") {
            Some(native::staging(reg).mob_ai.entry(id.into()).or_default())
        } else {
            staged(reg, kind)
        }
    };
    let Some(ai) = ai else {
        return code::INVALID_DEFINITION;
    };
    if ai.damage_accepted.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.damage_accepted = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_incoming_damage(reg: Reg, callback: abi::DamageObservedFn) -> i32 {
    // SAFETY: the caller borrows an active registration. This is one global observer per mod.
    let ai = unsafe { native::staging(reg) }
        .mob_ai
        .entry("*".into())
        .or_default();
    if ai.incoming_damage_observer.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.incoming_damage_observer = Some(callback);
    code::OK
}

fn dispatch_incoming_damage(
    victim: &dyn EntityBase,
    damage_type: DamageType,
    amount: f32,
    direct: Option<&dyn EntityBase>,
    causing: Option<&dyn EntityBase>,
) {
    let Some(callbacks) = INCOMING_DAMAGE_OBSERVERS.snapshot() else {
        return;
    };
    let world = victim.get_entity().world.load_full();
    let Some(server) = world.server.upgrade() else {
        return;
    };
    let source_id = |base: &dyn EntityBase| {
        let entity = base.get_entity();
        Arc::ptr_eq(&entity.world.load_full(), &world).then_some(entity.entity_id)
    };
    // The callback and its source IDs must refer to the same world snapshot.
    let causing = causing.and_then(source_id);
    let direct = direct.and_then(source_id);
    let source = EntityDamageEvent::new(world, victim.get_entity().entity_id, damage_type, amount)
        .with_source(causing, direct);
    let name = damage_type_name(&server, &damage_type);
    with_damage_source(&source, || {
        for callback in callbacks.iter() {
            // SAFETY: the world, victim and damage registry key are borrowed for this call.
            unsafe {
                callback(
                    ptr::from_ref(source.world.as_ref()).cast(),
                    ptr::from_ref(&victim).cast(),
                    Str::new(name.as_bytes()),
                    amount,
                );
            }
        }
    });
}

pub unsafe extern "C" fn on_damage_observed(
    reg: Reg,
    kind: Str,
    callback: abi::DamageObservedFn,
) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.damage_observed.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.damage_observed = Some(callback);
    code::OK
}

unsafe extern "C" fn on_armor_wear(reg: Reg, kind: Str, callback: abi::ArmorWearCallback) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.armor_wear.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.armor_wear = Some(callback);
    code::OK
}

pub fn armor_wear(base: &dyn EntityBase, damage_type: DamageType, amount: f32) {
    let Some(callback) =
        mobs::registered_kind(base).and_then(|kind| types().get(kind).and_then(|ai| ai.armor_wear))
    else {
        return;
    };
    let world = base.get_entity().world.load_full();
    let name = world.server.upgrade().map_or_else(
        || IDSetContent::to_string(&damage_type),
        |server| damage_type_name(&server, &damage_type),
    );
    // SAFETY: the world, entity and damage type remain live for the synchronous call.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&base).cast(),
            Str::new(name.as_bytes()),
            amount,
        );
    }
}

unsafe extern "C" fn on_heal(reg: Reg, kind: Str, callback: abi::HealCallback) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.heal.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.heal = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_use_mob(reg: Reg, kind: Str, callback: abi::UseMobFn) -> i32 {
    // SAFETY: registration and kind are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    if kind != "minecraft:villager" && !mobs::known(&staging.mobs, kind) {
        return code::INVALID_DEFINITION;
    }
    let ai = staging.mob_ai.entry(kind.to_owned()).or_default();
    if ai.use_mob.replace(callback).is_some() {
        return code::DUPLICATE_ID;
    }
    code::OK
}

pub unsafe extern "C" fn on_death(reg: Reg, kind: Str, callback: abi::MobDeathFn) -> i32 {
    // SAFETY: registration and kind are borrowed for this call.
    let ai = unsafe {
        if kind.str() == PLAYER_KIND {
            native::staging(reg)
                .mob_ai
                .entry(PLAYER_KIND.into())
                .or_default()
        } else if let Some(ai) = staged(reg, kind) {
            ai
        } else {
            return code::INVALID_DEFINITION;
        }
    };
    if ai.death.replace(callback).is_some() {
        return code::DUPLICATE_ID;
    }
    code::OK
}

pub unsafe extern "C" fn on_kill(reg: Reg, kind: Str, callback: abi::MobKillFn) -> i32 {
    // SAFETY: the staged registration and kind are live for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.kill.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.kill = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_death_tick(reg: Reg, kind: Str, callback: abi::MobDeathTickFn) -> i32 {
    // SAFETY: registration is live for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.death_tick.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.death_tick = Some(callback);
    code::OK
}

pub unsafe extern "C" fn on_death_drops_journaled(
    reg: Reg,
    kind: Str,
    callback: abi::MobDeathDropsFn,
) -> i32 {
    // SAFETY: registration and kind are live for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.death_drops.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.death_drops = Some(callback);
    code::OK
}

struct PendingDeathDrop {
    world: Arc<World>,
    entity_id: i32,
    uuid: uuid::Uuid,
    kind: &'static str,
    plan: abi::MobDeathDropsFn,
    last_attempt: bool,
}

static DEATH_DROP_QUEUE: Mutex<Vec<PendingDeathDrop>> = Mutex::new(Vec::new());
static HAS_DEATH_DROPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Run outside the entity tick's shared mutation guard, before ordinary world ticks.
pub fn journal_pending_deaths() {
    if !HAS_DEATH_DROPS.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let pending = std::mem::take(
        &mut *DEATH_DROP_QUEUE
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for drop in pending {
        let Some(entity) = drop.world.get_entity_by_id(drop.entity_id) else {
            // A corpse unloaded before this tick is queued again on its next death tick.
            continue;
        };
        let actor = entity.get_entity();
        if actor.entity_uuid != drop.uuid
            || actor.is_removed()
            || mobs::registered_kind(entity.as_ref()) != Some(drop.kind)
            || entity
                .get_living_entity()
                .is_none_or(|living| living.health.load() > 0.0)
        {
            continue;
        }
        if crate::entities::journal_death_drops(&drop.world, actor, drop.kind, drop.plan).is_none()
            && drop.last_attempt
        {
            crate::saved_data::fail_stop("mob death inventory could not be journaled");
        }
    }
}

thread_local! {
    static DEATH_TICK_ACTOR: Cell<Option<i32>> = const { Cell::new(None) };
}

pub fn in_death_tick(actor: i32) -> bool {
    DEATH_TICK_ACTOR.get() == Some(actor)
}

pub fn death_tick(base: &dyn EntityBase, tick: u8) {
    if base.get_entity().entity_type == &EntityType::ENDER_DRAGON {
        crate::dragon_fight_drops::death_tick(base.get_entity(), tick);
    }
    let Some(kind) = mobs::registered_kind(base) else {
        return;
    };
    let (callback, drops) = {
        let types = types();
        let Some(ai) = types.get(kind) else { return };
        (ai.death_tick, ai.death_drops)
    };
    if callback.is_none() && drops.is_none() {
        return;
    }
    let world = base.get_entity().world.load_full();
    if let Some(callback) = callback {
        struct Restore(Option<i32>);
        impl Drop for Restore {
            fn drop(&mut self) {
                DEATH_TICK_ACTOR.set(self.0);
            }
        }
        let _restore = Restore(DEATH_TICK_ACTOR.replace(Some(base.get_entity().entity_id)));
        // SAFETY: world and entity remain alive for the synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(world.as_ref()).cast(),
                ptr::from_ref(&base).cast(),
                tick,
            );
        }
    }
    if let Some(plan) = drops
        && let Some(living) = base.get_living_entity()
    {
        use std::sync::atomic::Ordering::Relaxed;
        if tick == u8::MAX {
            crate::saved_data::fail_stop("mob death inventory reached the removal limit");
        }
        // Pumpkin holds a shared mutation guard throughout this callback. Defer
        // removal until the next serial server tick can obtain the exclusive gate.
        living.death_animation_ticks.store(u8::MAX, Relaxed);
        let last_attempt = tick == u8::MAX - 1;
        if last_attempt {
            // Keep a checkpoint from this final attempt retryable after restart.
            living.death_time.store(0, Relaxed);
        }
        let actor = base.get_entity();
        DEATH_DROP_QUEUE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(PendingDeathDrop {
                world,
                entity_id: actor.entity_id,
                uuid: actor.entity_uuid,
                kind,
                plan,
                last_attempt,
            });
        HAS_DEATH_DROPS.store(true, std::sync::atomic::Ordering::Release);
    }
}

pub unsafe extern "C" fn on_merchant_close(
    reg: Reg,
    kind: Str,
    callback: abi::MerchantCloseFn,
) -> i32 {
    // SAFETY: registration is live for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.merchant_close.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.merchant_close = Some(callback);
    code::OK
}

pub fn merchant_close_callback(kind: &str) -> Option<abi::MerchantCloseFn> {
    types().get(kind).and_then(|ai| ai.merchant_close)
}

/// The loaded entity `id` in any world, with its world.
fn find(server: &Server, id: i32) -> Option<(Arc<World>, Arc<dyn EntityBase>)> {
    server.worlds.load().iter().find_map(|world| {
        world
            .get_entity_by_id(id)
            .map(|entity| (world.clone(), entity))
    })
}

// Serialize item-owner callbacks for the same target, including concurrent clicks
// by different players. A discarded target cannot be captured twice.
static LIVING_USES: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());

struct LivingUseGuard(i32);

impl LivingUseGuard {
    fn claim(id: i32) -> Option<Self> {
        crate::lock(&LIVING_USES).insert(id).then(|| Self(id))
    }
}

impl Drop for LivingUseGuard {
    fn drop(&mut self) {
        crate::lock(&LIVING_USES).remove(&self.0);
    }
}

/// Dispatch global pre-use, item-owner and then target-owner interaction.
pub struct UseMobHandler;

impl EventRwHandler<PlayerInteractEntityEvent> for UseMobHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut PlayerInteractEntityEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            dispatch_entity_use(
                event,
                crate::content::pre_use_living_callbacks(),
                crate::content::use_living_callback,
            );
        })
    }
}

// Host-dispatched registered mob uses cancel the vanilla carrier gesture.
// Only a successful committed payment can replace its native criterion event.
fn award_paid_registered_use(
    event: &PlayerInteractEntityEvent,
    before: &pumpkin_data::item_stack::ItemStack,
    result: i32,
    committed: bool,
) {
    use pumpkin_core::entity::{
        mob::piglin_ai::PiglinAi, player::advancement::trigger::AdvancementTrigger,
    };
    if !committed || !matches!(result, abi::USE_SUCCESS | abi::USE_CONSUME) || before.is_empty() {
        return;
    }
    let Some(kind) = mobs::registered_kind(event.target.as_ref()) else {
        return;
    };
    let is_baby = event
        .target
        .get_entity()
        .age
        .load(std::sync::atomic::Ordering::Relaxed)
        < 0;
    event
        .player
        .trigger_advancement(AdvancementTrigger::PlayerInteractedWithEntity {
            entity_type: kind.to_owned(),
            item_id: before.item.registry_key.to_string(),
            is_baby,
            player_wearing_safe_armor: PiglinAi::is_wearing_safe_armor(&event.player.living_entity),
        });
}

// A copied hand describes a first tame only after the same exact food
// image was published to its original slot, not merely proposed by a callback.
fn tame_payment_after(
    before: &pumpkin_data::item_stack::ItemStack,
    proposed: &pumpkin_data::item_stack::ItemStack,
    creative: bool,
    result: i32,
) -> Option<pumpkin_data::item_stack::ItemStack> {
    if before.is_empty() || !matches!(result, abi::USE_SUCCESS | abi::USE_CONSUME) {
        return None;
    }
    let mut paid = before.clone();
    if !creative {
        paid.decrement(1);
    }
    paid.are_equal(proposed).then_some(paid)
}

fn award_first_paid_tame(event: &PlayerInteractEntityEvent) {
    use pumpkin_core::entity::player::advancement::trigger::AdvancementTrigger;
    let Some(kind) = mobs::registered_kind(event.target.as_ref()) else {
        return;
    };
    if event.target.get_mob().is_some_and(|mob| {
        mob.is_tamed() && mob.get_owner_uuid() == Some(event.player.gameprofile.id)
    }) {
        event
            .player
            .trigger_advancement(AdvancementTrigger::TameAnimal {
                entity_type: kind.to_owned(),
            });
    }
}

#[allow(clippy::too_many_lines)]
fn dispatch_entity_use(
    event: &mut PlayerInteractEntityEvent,
    pre_callbacks: impl IntoIterator<Item = (usize, abi::UseMobFn)>,
    item_callback: impl FnOnce(u16) -> Option<abi::UseMobFn>,
) {
    use pumpkin_protocol::java::server::play::ActionType;
    // Java 26.3 sends a single InteractAt for a right-click.
    if event.cancelled() || !matches!(event.action, ActionType::InteractAt) {
        return;
    }
    let target_callback = mobs::storage_kind(event.target.as_ref())
        .and_then(|kind| types().get(kind).and_then(|ai| ai.use_mob))
        .or_else(|| crate::native_entity::use_callback(event.target.as_ref()));
    let player = event.player.clone();
    let world = player.world();
    let hand = event.hand;
    let inventory = player.inventory();
    // Bind the copied hand to its physical slot under the selection fence.
    // A busy fence only disables the optional durable operation.
    let (before, slot) = inventory.try_selection_gate().map_or_else(
        || (inventory.get_stack_in_hand(hand), None),
        |_selection| {
            let slot = match hand {
                pumpkin_util::Hand::Right => usize::from(inventory.get_selected_slot()),
                pumpkin_util::Hand::Left => {
                    pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT
                }
            };
            (inventory.get_stack_in_hand(hand), Some(slot))
        },
    );
    let mut stack = before.clone();
    let context = abi::UseMob {
        sneaking: event.sneaking,
        creative: player.is_creative(),
        main_hand: hand == pumpkin_util::Hand::Right,
    };
    let mut callbacks = pre_callbacks
        .into_iter()
        .map(|(owner, callback)| (Some(owner), callback))
        .chain(
            (!before.is_empty())
                .then(|| item_callback(before.item.id))
                .flatten()
                .map(|callback| (None, callback)),
        )
        .peekable();
    if event.target.get_living_entity().is_some() && callbacks.peek().is_some() {
        let Some(_claim) = LivingUseGuard::claim(event.target.get_entity().entity_id) else {
            event.set_cancelled(true);
            return;
        };
        if !event
            .target
            .get_living_entity()
            .is_some_and(pumpkin_core::entity::living::LivingEntity::is_alive)
            || event
                .target
                .get_entity()
                .removed
                .load(std::sync::atomic::Ordering::Acquire)
            || slot.is_none()
            || !inventory.get_stack_in_hand(hand).are_equal(&before)
        {
            event.set_cancelled(true);
            return;
        }
        for (owner, callback) in callbacks {
            let (result, committed) = crate::native_entity::with_clicked_hit(
                event.target.as_ref(),
                event.target_position,
                || {
                    crate::interaction::with_pre_living_owner(owner, || {
                        crate::interaction::use_mob(
                            callback,
                            &world,
                            &player,
                            (&mut stack, hand, slot),
                            event.target.as_ref(),
                            &context,
                        )
                    })
                },
            );
            if committed || result != abi::USE_PASS {
                if !committed
                    && matches!(result, abi::USE_SUCCESS | abi::USE_CONSUME)
                    && !stack.are_equal(&before)
                    && let Some(slot) = slot
                {
                    inventory.set_slot(slot, stack.clone());
                    player.sync_hand_slot(slot, stack);
                }
                award_paid_registered_use(event, &before, result, committed);
                event.set_cancelled(true);
                return;
            }
            // Pass leaves the next callback and the original hand intact.
            stack = before.clone();
            if event
                .target
                .get_entity()
                .removed
                .load(std::sync::atomic::Ordering::Acquire)
            {
                event.set_cancelled(true);
                return;
            }
        }
    }
    let Some(callback) = target_callback else {
        return;
    };
    // Serialize actor-owner item callbacks too. A first ownership transition
    // is attributable to this used hand, not a second player's later click.
    let _target_claim = if event.target.get_mob().is_some() {
        let Some(claim) = LivingUseGuard::claim(event.target.get_entity().entity_id) else {
            event.set_cancelled(true);
            return;
        };
        Some(claim)
    } else {
        None
    };
    let was_unowned = event
        .target
        .get_mob()
        .is_some_and(|mob| mob.get_owner_uuid().is_none());
    let (result, committed) = crate::native_entity::with_clicked_hit(
        event.target.as_ref(),
        event.target_position,
        || {
            crate::interaction::with_pre_living_owner(None, || {
                crate::interaction::use_mob(
                    callback,
                    &world,
                    &player,
                    (&mut stack, hand, slot),
                    event.target.as_ref(),
                    &context,
                )
            })
        },
    );
    let expected_tame_payment = if was_unowned {
        tame_payment_after(&before, &stack, context.creative, result)
    } else {
        None
    };
    if !committed && !stack.are_equal(&before) {
        inventory.set_stack_in_hand(hand, stack);
    }
    if committed || result != abi::USE_PASS {
        award_paid_registered_use(event, &before, result, committed);
        if let (Some(slot), Some(expected)) = (slot, expected_tame_payment)
            && inventory.get_slot(slot).are_equal(&expected)
        {
            award_first_paid_tame(event);
        }
        event.set_cancelled(true);
    }
}

/// Tells a mod mob type's callback that one of its mobs died, before its loot drops.
pub struct DeathHandler;

#[derive(Clone)]
struct DeathContext {
    victim: i32,
    damage_type: String,
    direct: i32,
    causing: i32,
}

thread_local! {
    static DEATH_SOURCE: std::cell::RefCell<Option<DeathContext>> =
        const { std::cell::RefCell::new(None) };
}

struct RestoreDeathSource(Option<DeathContext>);

pub fn in_death_callback(victim: i32) -> bool {
    DEATH_SOURCE.with_borrow(|context| context.as_ref().is_some_and(|c| c.victim == victim))
}

impl Drop for RestoreDeathSource {
    fn drop(&mut self) {
        DEATH_SOURCE.replace(self.0.take());
    }
}

pub unsafe extern "C" fn death_source(
    raw: EntityRef,
    direct: *mut i32,
    causing: *mut i32,
    out: abi::Sink,
) -> bool {
    // SAFETY: borrowed entity and caller-owned outputs.
    let Some(entity) = (unsafe { entity(raw) }) else {
        return false;
    };
    let Some(context) = DEATH_SOURCE.with_borrow(|context| {
        context
            .as_ref()
            .filter(|context| context.victim == entity.get_entity().entity_id)
            .cloned()
    }) else {
        return false;
    };
    if direct.is_null() || causing.is_null() {
        return false;
    }
    // SAFETY: both outputs were checked non-null and the sink is borrowed for this call.
    unsafe {
        direct.write(context.direct);
        causing.write(context.causing);
        (out.put)(out.ctx, 0, Str::new(context.damage_type.as_bytes()));
    };
    true
}

impl EventRwHandler<EntityDeathEvent> for DeathHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDeathEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if crate::lock(&PLAYER_DEATH).is_empty()
                && !crate::living_death::active()
                && types()
                    .values()
                    .all(|ai| ai.death.is_none() && ai.kill.is_none())
            {
                return;
            }
            let Some((world, entity)) = find(server, event.entity_id) else {
                return;
            };
            if crate::living_death::active() {
                let damage = event
                    .damage_type
                    .as_ref()
                    .map(|damage| damage_type_name(server, damage));
                crate::living_death::dispatch(
                    &world,
                    entity.as_ref(),
                    event.direct_entity_id,
                    event.causing_entity_id,
                    damage.as_deref(),
                );
            }
            let player_handlers = if entity.get_player().is_some() {
                crate::lock(&PLAYER_DEATH).clone()
            } else {
                Vec::new()
            };
            let killer = event
                .causing_entity_id
                .or(event.direct_entity_id)
                .and_then(|id| world.get_entity_by_id(id));
            let (death, kill) = {
                let bindings = types();
                let death = mobs::registered_kind(entity.as_ref())
                    .and_then(|kind| bindings.get(kind).and_then(|ai| ai.death));
                let kill = killer
                    .as_deref()
                    .and_then(mobs::registered_kind)
                    .and_then(|kind| bindings.get(kind).and_then(|ai| ai.kill));
                (death, kill)
            };
            if player_handlers.is_empty() && death.is_none() && kill.is_none() {
                return;
            }
            let base: &dyn EntityBase = entity.as_ref();
            let _restore =
                RestoreDeathSource(DEATH_SOURCE.replace(event.damage_type.map(|damage| {
                    DeathContext {
                        victim: event.entity_id,
                        damage_type: damage_type_name(server, &damage),
                        direct: event.direct_entity_id.unwrap_or(-1),
                        causing: event.causing_entity_id.unwrap_or(-1),
                    }
                })));
            for callback in player_handlers.into_iter().chain(death) {
                // SAFETY: the synchronous event runs with the dying entity still indexed.
                unsafe {
                    callback(
                        ptr::from_ref(world.as_ref()).cast(),
                        ptr::from_ref(&base).cast(),
                    );
                }
            }
            if let (Some(killer), Some(kill)) = (killer.as_deref(), kill) {
                // SAFETY: the world, killer and victim outlive the synchronous callback.
                let suppressed = unsafe {
                    kill(
                        ptr::from_ref(world.as_ref()).cast(),
                        ptr::from_ref(&killer).cast(),
                        ptr::from_ref(&base).cast(),
                    )
                };
                if suppressed {
                    mobs::suppress_native_loot(base);
                }
            }
        })
    }
}

/// Commit a mod's staged AI after its registration succeeded.
pub fn register(mut staged: BTreeMap<String, TypeAi>) {
    if let Some(global) = staged.remove("*") {
        if let Some(callback) = global.damage_accepted {
            ANY_DAMAGE_ACCEPTED.push(callback);
        }
        if let Some(callback) = global.incoming_damage_observer
            && !INCOMING_DAMAGE_OBSERVERS.push_if_installed(callback, || {
                pumpkin_core::entity::living::install_incoming_damage_observer(
                    dispatch_incoming_damage,
                )
            })
        {
            tracing::error!("moddedmc: native incoming damage observer hook is already installed");
        }
    }
    if let Some(player) = staged.remove(PLAYER_KIND) {
        if let Some(callback) = player.damage_accepted {
            PLAYER_DAMAGE_ACCEPTED.push(callback);
        }
        if let Some(callback) = player.hurt {
            PLAYER_HURT.push(callback);
        }
        if let Some(callback) = player.death {
            crate::lock(&PLAYER_DEATH).push(callback);
        }
    }
    let mut types = types_mut();
    for (kind, ai) in staged {
        let entry = types.entry(kind).or_default();
        entry.replace |= ai.replace;
        entry.goals.extend(ai.goals);
        entry.navigation.extend(ai.navigation);
        entry.native.extend(ai.native);
        entry.navigator = entry.navigator.or(ai.navigator);
        entry.swimming = entry.swimming.or(ai.swimming);
        entry.vanilla_tempt.extend(ai.vanilla_tempt);
        entry.vanilla_avoid.extend(ai.vanilla_avoid);
        entry.vanilla_targets.extend(ai.vanilla_targets);
        entry.breeding = entry.breeding.or(ai.breeding);
        entry.hurt = entry.hurt.or(ai.hurt);
        entry.hurt_final = entry.hurt_final.or(ai.hurt_final);
        entry.damage_accepted = entry.damage_accepted.or(ai.damage_accepted);
        entry.damage_observed = entry.damage_observed.or(ai.damage_observed);
        entry.damage_rejected = entry.damage_rejected.or(ai.damage_rejected);
        entry.heal = entry.heal.or(ai.heal);
        entry.armor_wear = entry.armor_wear.or(ai.armor_wear);
        entry.target_changed = entry.target_changed.or(ai.target_changed);
        entry.active_target_filter = entry.active_target_filter.or(ai.active_target_filter);
        entry.use_mob = entry.use_mob.or(ai.use_mob);
        entry.death = entry.death.or(ai.death);
        entry.kill = entry.kill.or(ai.kill);
        entry.death_tick = entry.death_tick.or(ai.death_tick);
        entry.death_drops = entry.death_drops.or(ai.death_drops);
        entry.merchant_close = entry.merchant_close.or(ai.merchant_close);
    }
}

pub struct HealHandler;
impl EventRwHandler<EntityRegainHealthEvent> for HealHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityRegainHealthEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled()
                || (!crate::custom_effects::has_heal_policies()
                    && types().values().all(|ai| ai.heal.is_none()))
            {
                return;
            }
            let Some((world, entity)) = find(server, event.entity_id) else {
                return;
            };
            if !crate::custom_effects::allows_heal(entity.as_ref(), event.amount) {
                event.set_cancelled(true);
                return;
            }
            let Some(callback) = mobs::registered_kind(entity.as_ref())
                .and_then(|kind| types().get(kind).and_then(|ai| ai.heal))
            else {
                return;
            };
            let base: &dyn EntityBase = entity.as_ref();
            // SAFETY: world and entity remain live for this synchronous callback.
            if !unsafe {
                callback(
                    Arc::as_ptr(&world).cast(),
                    (&raw const base).cast(),
                    event.amount,
                )
            } {
                event.set_cancelled(true);
            }
        })
    }
}

static HURT_COOLDOWN: OnceLock<Mutex<Vec<abi::HurtCooldownFn>>> = OnceLock::new();

pub unsafe extern "C" fn on_hurt_cooldown(reg: Reg, callback: abi::HurtCooldownFn) -> i32 {
    // SAFETY: registration is active for this call.
    let slot = &mut unsafe { native::staging(reg) }.hurt_cooldown;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn register_hurt_cooldown(callback: Option<abi::HurtCooldownFn>) {
    if let Some(callback) = callback {
        crate::lock(HURT_COOLDOWN.get_or_init(Mutex::default)).push(callback);
    }
}

/// Asks a mod mob type's hurt callback about each hit as vanilla `hurt` starts.
pub struct HurtHandler;

impl EventRwHandler<EntityDamageEvent> for HurtHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled()
                || (HURT_COOLDOWN.get().is_none()
                    && !PLAYER_HURT.has_any()
                    && types().values().all(|ai| ai.hurt.is_none()))
            {
                return;
            }
            let Some((world, entity)) = find(server, event.entity_id) else {
                return;
            };
            let base: &dyn EntityBase = entity.as_ref();
            let players;
            let mob;
            let callbacks = if base.get_player().is_some() {
                players = PLAYER_HURT.snapshot();
                players.as_deref().unwrap_or(&[])
            } else {
                mob = mobs::registered_kind(base)
                    .and_then(|kind| types().get(kind).and_then(|ai| ai.hurt));
                mob.as_slice()
            };
            for callback in callbacks {
                // Native hurt callbacks expect the stable Minecraft registry key.
                // The display string is not a protocol identifier and can differ
                // from the original resource location (or be locale-dependent).
                // `registry_key` is the death message id (`inFire`); this is `minecraft:in_fire`.
                let name = damage_type_name(server, &event.damage_type);
                let (take, amount) = with_damage_source(event, || {
                    INCOMING_DAMAGE.set(Some(event.damage));
                    // SAFETY: the world, the mob and the name outlive this synchronous callback.
                    let take = unsafe {
                        callback(
                            ptr::from_ref(world.as_ref()).cast(),
                            ptr::from_ref(&base).cast(),
                            Str::new(name.as_bytes()),
                            event.damage,
                        )
                    };
                    (take, INCOMING_DAMAGE.get().unwrap_or(event.damage))
                });
                if take {
                    event.damage = amount;
                } else {
                    event.set_cancelled(true);
                    return;
                }
            }
            if let (Some(callbacks), Some(living)) = (HURT_COOLDOWN.get(), base.get_living_entity())
            {
                let callbacks = crate::lock(callbacks).clone();
                let id = Str::new(event.damage_type.message_id.as_bytes());
                // SAFETY: the world, entity and static damage message ID are live for the call.
                if callbacks.iter().any(|callback| unsafe {
                    callback(
                        ptr::from_ref(world.as_ref()).cast(),
                        ptr::from_ref(&base).cast(),
                        id,
                    )
                }) {
                    living
                        .hurt_cooldown
                        .store(0, std::sync::atomic::Ordering::Relaxed);
                }
            }
        })
    }
}

/// Dispatch damage after mitigation to the registered mod mob.
pub struct HurtFinalHandler;

impl EventRwHandler<EntityDamageFinalEvent> for HurtFinalHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageFinalEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if types().values().all(|ai| ai.hurt_final.is_none()) {
                return;
            }
            let Some((world, entity)) = find(server, event.hit.entity_id) else {
                return;
            };
            let Some(callback) = mobs::registered_kind(entity.as_ref())
                .and_then(|kind| types().get(kind).and_then(|ai| ai.hurt_final))
            else {
                return;
            };
            let name = IDSetContent::to_string(&event.hit.damage_type);
            let base: &dyn EntityBase = entity.as_ref();
            // SAFETY: the world, mob and name outlive the synchronous callback.
            let amount = with_damage_source(&event.hit, || unsafe {
                callback(
                    ptr::from_ref(world.as_ref()).cast(),
                    ptr::from_ref(&base).cast(),
                    Str::new(name.as_bytes()),
                    event.hit.damage,
                    event.lethal,
                    event.absorption,
                )
            });
            if amount.is_finite() {
                event.hit.damage = amount.max(0.0);
            }
        })
    }
}

/// Dispatch only accepted hits, with their original source scope restored.
pub struct DamageAcceptedHandler;

pub struct DamageObservedHandler;

impl EventRwHandler<EntityDamageObservedEvent> for DamageObservedHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageObservedEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if types().values().all(|ai| ai.damage_observed.is_none()) {
                return;
            }
            let Some((world, entity)) = find(server, event.hit.entity_id) else {
                return;
            };
            let Some(callback) = mobs::registered_kind(entity.as_ref())
                .and_then(|kind| types().get(kind).and_then(|ai| ai.damage_observed))
            else {
                return;
            };
            let name = damage_type_name(server, &event.hit.damage_type);
            let base: &dyn EntityBase = entity.as_ref();
            // SAFETY: world, entity and name outlive this synchronous callback.
            with_damage_source(&event.hit, || unsafe {
                callback(
                    ptr::from_ref(world.as_ref()).cast(),
                    ptr::from_ref(&base).cast(),
                    Str::new(name.as_bytes()),
                    event.hit.damage,
                );
            });
        })
    }
}

impl EventRwHandler<EntityDamageAcceptedEvent> for DamageAcceptedHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageAcceptedEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let watch_players = PLAYER_DAMAGE_ACCEPTED.has_any();
            let all = ANY_DAMAGE_ACCEPTED.snapshot();
            if all.is_none()
                && !watch_players
                && types().values().all(|ai| ai.damage_accepted.is_none())
            {
                return;
            }
            let Some((world, entity)) = find(server, event.hit.entity_id) else {
                return;
            };
            let players = if entity.get_player().is_some() {
                PLAYER_DAMAGE_ACCEPTED.snapshot()
            } else {
                None
            };
            let mob = mobs::registered_kind(entity.as_ref())
                .and_then(|kind| types().get(kind).and_then(|ai| ai.damage_accepted));
            if all.is_none() && players.is_none() && mob.is_none() {
                return;
            }
            let name = damage_type_name(server, &event.hit.damage_type);
            let base: &dyn EntityBase = entity.as_ref();
            with_damage_source(&event.hit, || {
                for callback in players
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .copied()
                    .chain(mob)
                    .chain(all.as_deref().unwrap_or(&[]).iter().copied())
                {
                    // SAFETY: world, entity and name outlive this synchronous callback.
                    unsafe {
                        callback(
                            ptr::from_ref(world.as_ref()).cast(),
                            ptr::from_ref(&base).cast(),
                            Str::new(name.as_bytes()),
                            event.hit.damage,
                            event.health_damage,
                            event.absorbed_damage,
                        );
                    }
                }
            });
        })
    }
}

/// Dispatch rejected hits synchronously, even when immunity prevented the pre-hit callback.
pub struct DamageRejectedHandler;

impl EventRwHandler<EntityDamageRejectedEvent> for DamageRejectedHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageRejectedEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if types().values().all(|ai| ai.damage_rejected.is_none()) {
                return;
            }
            let Some((world, entity)) = find(server, event.hit.entity_id) else {
                return;
            };
            let Some(callback) = mobs::registered_kind(entity.as_ref())
                .and_then(|kind| types().get(kind).and_then(|ai| ai.damage_rejected))
            else {
                return;
            };
            let name = damage_type_name(server, &event.hit.damage_type);
            let base: &dyn EntityBase = entity.as_ref();
            // SAFETY: world, entity and name outlive this synchronous callback.
            with_damage_source(&event.hit, || unsafe {
                callback(
                    ptr::from_ref(world.as_ref()).cast(),
                    ptr::from_ref(&base).cast(),
                    Str::new(name.as_bytes()),
                    event.hit.damage,
                );
            });
        })
    }
}

/// Give a mod mob its type's goals as it joins a world.
pub fn attach(entity: &Arc<dyn EntityBase>) {
    let Some(mob) = entity.get_mob() else { return };
    let Some(kind) = mobs::registered_kind(entity.as_ref()) else {
        let (temptations, goals, avoidance, targets) = {
            let mut types = types_mut();
            let Some(ai) = types.get_mut(entity.get_entity().entity_type.registry_key()) else {
                return;
            };
            (
                ai.temptations(),
                ai.goals.clone(),
                ai.vanilla_avoid.clone(),
                ai.vanilla_targets.clone(),
            )
        };
        let me = mob.get_mob_entity();
        for (priority, goal) in temptations {
            me.goals_selector.add_managed_goal(priority, Box::new(goal));
        }
        for avoid in avoidance {
            use pumpkin_core::entity::ai::{
                goal::avoid_entity::AvoidEntityGoal, target_match::TargetMatch,
            };
            let selector = if avoid.target_selector {
                &me.target_selector
            } else {
                &me.goals_selector
            };
            let target_match = mobs::target_carrier(&avoid.avoid_kind)
                .map_or(TargetMatch::Mob, |(_, carrier)| TargetMatch::Type(carrier));
            let goal = AvoidEntityGoal::new(
                target_match,
                avoid.distance,
                avoid.slow_speed,
                avoid.fast_speed,
            )
            .matching_logical(avoid.avoid_kind, |candidate, kind| {
                mobs::registered_kind(candidate) == Some(kind)
            });
            selector.add_managed_goal(avoid.priority, Box::new(goal));
        }
        for target in targets {
            let priority = target.priority;
            if let Some(goal) = target.goal(mob) {
                me.target_selector.add_managed_goal(priority, goal);
            }
        }
        for goal in goals {
            let selector = if goal.controls & goal_control::TARGET == 0 {
                &me.goals_selector
            } else {
                &me.target_selector
            };
            if let Some(instance) = goal.instantiate() {
                selector.add_managed_goal_before_native(goal.priority, instance);
            }
        }
        return;
    };
    attach_registered(entity, mob, kind);
}

fn attach_registered(entity: &Arc<dyn EntityBase>, mob: &dyn Mob, kind: &str) {
    let me = mob.get_mob_entity();
    mobs::restore_geometry(entity.get_entity(), kind);
    mobs::restore_sounds(entity.get_entity(), kind);
    mobs::restore_lifecycle(entity.as_ref(), kind);
    mobs::default_loot(me, kind);
    let (replace, goals, navigation, native, filter, breeding, navigator, swimming, temptations) =
        match types_mut().get_mut(kind) {
            Some(ai) => (
                ai.replace,
                ai.goals.clone(),
                ai.navigation.clone(),
                ai.native.clone(),
                ai.active_target_filter,
                ai.breeding,
                ai.navigator,
                ai.swimming,
                ai.temptations(),
            ),
            None => return,
        };
    if replace {
        me.goals_selector.clear(mob);
        me.target_selector.clear(mob);
    } else {
        // Carrier defaults would otherwise run alongside the staged replacements.
        if navigation
            .iter()
            .any(|goal| goal.kind == native_goal::FOLLOW_PARENT)
        {
            me.goals_selector
                .remove_native_goal::<FollowParentGoal>(mob, None);
        }
        if navigation
            .iter()
            .any(|goal| goal.kind == native_goal::BABY_ESCAPE_DANGER)
        {
            me.goals_selector
                .remove_native_goal::<EscapeDangerGoal>(mob, None);
        }
    }
    if let Some(mode) = breeding {
        me.goals_selector.remove_goal::<BreedGoal>(mob);
        if let breeding::Mode::Birth {
            priority, speed, ..
        } = mode
        {
            me.goals_selector.add_goal(priority, BreedGoal::new(speed));
        }
    }
    if let Some(navigator) = navigator {
        *me.navigator.lock().unwrap_or_else(PoisonError::into_inner) = native_navigator(navigator);
    }
    if let Some(control) = swimming {
        use pumpkin_core::entity::ai::control::{
            aquatic_move_control::AquaticMoveControl,
            smooth_swimming_move_control::SmoothSwimmingMoveControl,
        };
        *crate::lock(&me.move_control) = match control {
            Swimming::Smooth(c) => Box::new(SmoothSwimmingMoveControl::new(
                c.max_turn_x,
                c.max_turn_y,
                c.water_speed,
                c.land_speed,
                c.apply_gravity,
            )),
            Swimming::Aquatic {
                speed,
                yaw_limit,
                lava,
            } => Box::new(AquaticMoveControl::new(speed, yaw_limit, lava)),
        };
    }
    for (priority, goal) in temptations {
        me.goals_selector.add_managed_goal(priority, Box::new(goal));
    }
    for (priority, goal) in native {
        goal.install(entity, mob, priority, filter);
    }
    for navigation in navigation {
        navigation.install(&me.goals_selector);
    }
    for goal in goals {
        let selector = if goal.controls & goal_control::TARGET == 0 {
            &me.goals_selector
        } else {
            &me.target_selector
        };
        if let Some(instance) = goal.instantiate() {
            selector.add_managed_goal(goal.priority, instance);
        }
    }
}

struct ModGoal {
    key: u64,
    controls: u32,
    handler: Handler<stateful::Instance>,
}

impl ModGoal {
    fn ask(&mut self, phase: u32, mob: &dyn Mob) -> bool {
        let world = mob.get_entity().world.load_full();
        let base: &dyn EntityBase = mob;
        let world_ref = ptr::from_ref(world.as_ref()).cast();
        let entity_ref = ptr::from_ref(&base).cast();
        match &mut self.handler {
            // SAFETY: the world and the mob outlive this synchronous callback.
            Handler::Shared(callback) => unsafe {
                callback(phase, self.key, world_ref, entity_ref)
            },
            Handler::Stateful(instance) => instance.ask(phase, world_ref, entity_ref),
        }
    }
}

impl Goal for ModGoal {
    fn debug_key(&self) -> Option<u64> {
        Some(self.key)
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        self.ask(abi::goal_phase::CAN_START, mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.ask(abi::goal_phase::CONTINUE, mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.ask(abi::goal_phase::START, mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.ask(abi::goal_phase::STOP, mob);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.ask(abi::goal_phase::TICK, mob);
    }

    fn should_run_every_tick(&self) -> bool {
        self.controls & goal_control::REDUCED_TICK == 0
    }

    fn controls(&self) -> Controls {
        [
            (goal_control::MOVE, Controls::MOVE),
            (goal_control::LOOK, Controls::LOOK),
            (goal_control::JUMP, Controls::JUMP),
            (goal_control::TARGET, Controls::TARGET),
        ]
        .into_iter()
        .filter(|(bit, _)| self.controls & bit != 0)
        .fold(Controls::empty(), |all, (_, control)| all | control)
    }

    fn tick_reach(
        &self,
        mob: &dyn Mob,
        running: bool,
    ) -> Option<pumpkin_core::entity::ai::goal::GoalReach> {
        if running || self.controls & goal_control::CHECK_DORMANT == 0 {
            return None;
        }
        let Handler::Shared(callback) = &self.handler else {
            return None;
        };
        let world = mob.get_entity().world.load_full();
        let base: &dyn EntityBase = mob;
        let world_ref = ptr::from_ref(world.as_ref()).cast();
        let entity_ref = ptr::from_ref(&base).cast();
        // SAFETY: the world and the mob outlive this synchronous callback.
        let dormant =
            unsafe { callback(abi::goal_phase::IS_DORMANT, self.key, world_ref, entity_ref) };
        dormant.then(pumpkin_core::entity::ai::goal::GoalReach::default)
    }
}

/// # Safety
/// `raw` is an entity a callback passed, still live.
unsafe fn mob<'a>(raw: EntityRef) -> Option<&'a dyn Mob> {
    // SAFETY: the caller passes a live entity.
    unsafe { entity(raw) }?.get_mob()
}

/// # Safety
/// `raw` is a live borrowed entity reference or null.
pub unsafe extern "C" fn actor_path_malus(raw: EntityRef, x: i32, y: i32, z: i32) -> f32 {
    // SAFETY: the actor is borrowed for this callback.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return f32::NAN;
    };
    let mob_entity = mob.get_mob_entity();
    let entity = &mob_entity.living_entity.entity;
    let world = entity.world.load_full();
    if y < world.dimension.min_y
        || y >= world.dimension.min_y + world.dimension.height
        || !(-30_000_000..30_000_000).contains(&x)
        || !(-30_000_000..30_000_000).contains(&z)
    {
        return f32::NAN;
    }
    // Vanilla GoalUtils.hasMalus uses the land node type even for flying mobs.
    let mut context = PathfindingContext::new(entity.block_pos.load().0, world);
    let path_type = context.get_land_node_type(Vector3::new(x, y, z));
    mob_entity
        .navigator
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_pathfinding_malus(path_type)
}

fn finite(Vec3([x, y, z]): Vec3) -> Option<Vector3<f64>> {
    (x.is_finite() && y.is_finite() && z.is_finite()).then(|| Vector3::new(x, y, z))
}

fn native_navigator(profile: abi::MobNavigator) -> Navigator {
    use abi::MobNavigator::{
        Amphibious, AmphibiousSwimmer, BreachingSwimmer, Flying, Ground, GroundWoodenDoors,
        LiquidBreachingSwimmer, LiquidGround, RegisteredFluidSwimmer, Swimming,
    };
    match profile {
        Ground => Navigator::ground(),
        GroundWoodenDoors => {
            let mut navigator = Navigator::ground();
            navigator.set_can_open_doors(true);
            navigator
        }
        Flying => Navigator::flying(),
        Swimming | BreachingSwimmer => {
            // WaterAnimal sets this on the mob. Replacing a carrier navigator
            // would otherwise restore the land penalty and reject water samples.
            let mut navigator = Navigator::water_bound(matches!(profile, BreachingSwimmer));
            navigator.set_pathfinding_malus(PathType::Water, 0.0);
            navigator
        }
        Amphibious => Navigator::amphibious(true),
        LiquidBreachingSwimmer => Navigator::liquid_breaching(),
        LiquidGround => Navigator::liquid_ground(),
        RegisteredFluidSwimmer => Navigator::registered_fluid_swimmer(),
        AmphibiousSwimmer => Navigator::amphibious_swimmer(),
    }
}

const fn decode_navigator(profile: u8) -> Option<abi::MobNavigator> {
    use abi::MobNavigator::{
        Amphibious, AmphibiousSwimmer, BreachingSwimmer, Flying, Ground, GroundWoodenDoors,
        LiquidBreachingSwimmer, LiquidGround, RegisteredFluidSwimmer, Swimming,
    };
    Some(match profile {
        0 => Ground,
        1 => Flying,
        2 => Swimming,
        3 => Amphibious,
        4 => BreachingSwimmer,
        5 => LiquidBreachingSwimmer,
        6 => LiquidGround,
        7 => RegisteredFluidSwimmer,
        8 => AmphibiousSwimmer,
        9 => GroundWoodenDoors,
        _ => return None,
    })
}

unsafe extern "C" fn configure_navigator(reg: Reg, kind: Str, profile: u8) -> i32 {
    let Some(navigator) = decode_navigator(profile) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the registration and kind string are live for the call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.navigator.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.navigator = Some(navigator);
    code::OK
}

unsafe extern "C" fn set_navigator(raw: EntityRef, profile: u8) -> bool {
    // SAFETY: the entity handle is borrowed synchronously.
    let (Some(base), Some(profile)) = (unsafe { entity(raw) }, decode_navigator(profile)) else {
        return false;
    };
    if crate::mobs::registered_kind(base).is_none() {
        return false;
    }
    let Some(mob) = base.get_mob() else {
        return false;
    };
    *mob.get_mob_entity()
        .navigator
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = native_navigator(profile);
    true
}

unsafe extern "C" fn navigation_waypoint(raw: EntityRef, out: *mut Vec3, speed: *mut f64) -> bool {
    // SAFETY: the entity and both outputs are borrowed for this call.
    let (Some(mob), Some(out), Some(speed)) =
        (unsafe { mob(raw) }, unsafe { out.as_mut() }, unsafe {
            speed.as_mut()
        })
    else {
        return false;
    };
    let steered = mob.get_mob_entity().steered();
    let nav = steered.navigator();
    let Some(position) = nav
        .get_path()
        .filter(|path| !path.is_done())
        .and_then(|path| {
            path.get_next_entity_pos(steered.mob_entity().living_entity.entity.width())
        })
    else {
        return false;
    };
    *out = Vec3([position.x, position.y, position.z]);
    *speed = nav.get_speed_modifier();
    true
}

pub static STEERING: abi::MobSteeringV1 = abi::MobSteeringV1 {
    size: size_of::<abi::MobSteeringV1>(),
    set_speed,
    smooth_swimming,
};

pub static AQUATIC_STEERING: abi::MobSteeringV2 = abi::MobSteeringV2 {
    size: size_of::<abi::MobSteeringV2>(),
    aquatic,
};

pub static GROUND_STEERING: abi::MobSteeringV3 = abi::MobSteeringV3 {
    size: size_of::<abi::MobSteeringV3>(),
    ground,
};

unsafe extern "C" fn ground(reg: Reg, kind: Str) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    if staging
        .mob_ai
        .get(kind)
        .is_some_and(|ai| ai.swimming.is_some())
    {
        return code::DUPLICATE_ID;
    }
    mobs::stage_ground_movement(&mut staging.mobs, kind)
}

fn valid_aquatic(speed: f32, yaw_limit: f32) -> bool {
    (0.0..=8.0).contains(&speed) && (0.0..=180.0).contains(&yaw_limit)
}

unsafe extern "C" fn aquatic(reg: Reg, kind: Str, speed: f32, yaw_limit: f32, lava: bool) -> i32 {
    if speed == 0.0 || !valid_aquatic(speed, yaw_limit) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and kind are borrowed for this call.
    unsafe {
        stage_swimming(
            reg,
            kind,
            Swimming::Aquatic {
                speed,
                yaw_limit,
                lava,
            },
        )
    }
}

unsafe extern "C" fn smooth_swimming(reg: Reg, kind: Str, control: abi::SmoothSwimming) -> i32 {
    if !(0..=180).contains(&control.max_turn_x)
        || !(0..=180).contains(&control.max_turn_y)
        || !(0.0..=8.0).contains(&control.water_speed)
        || !(0.0..=8.0).contains(&control.land_speed)
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and kind are borrowed for this call.
    unsafe { stage_swimming(reg, kind, Swimming::Smooth(control)) }
}

unsafe fn stage_swimming(reg: Reg, kind: Str, control: Swimming) -> i32 {
    // SAFETY: the caller borrows both inputs for registration.
    if unsafe { mobs::uses_ground_movement(&native::staging(reg).mobs, kind.str()) } {
        return code::DUPLICATE_ID;
    }
    // SAFETY: registration and kind are borrowed for this call.
    let Some(ai) = (unsafe { staged(reg, kind) }) else {
        return code::INVALID_DEFINITION;
    };
    if ai.swimming.is_some() {
        return code::DUPLICATE_ID;
    }
    ai.swimming = Some(control);
    code::OK
}

unsafe extern "C" fn set_speed(raw: EntityRef, speed: f32) -> bool {
    if !(0.0..=64.0).contains(&speed) {
        return false;
    }
    // SAFETY: the entity is live for the synchronous callback.
    let Some(mob) = (unsafe { entity(raw) })
        .filter(|base| crate::mobs::registered_kind(*base).is_some())
        .and_then(|base| base.get_mob())
    else {
        return false;
    };
    mob.get_mob_entity().set_speed(speed);
    true
}

unsafe extern "C" fn set_aquatic_control(
    raw: EntityRef,
    multiplier: f32,
    yaw_limit: f32,
    lava: bool,
) -> bool {
    use pumpkin_core::entity::ai::control::{
        aquatic_move_control::AquaticMoveControl, move_control::MoveControl,
    };
    if !valid_aquatic(multiplier, yaw_limit) {
        return false;
    }
    // SAFETY: the entity handle is borrowed for this synchronous callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if crate::mobs::registered_kind(base).is_none() {
        return false;
    }
    let Some(mob) = base.get_mob() else {
        return false;
    };
    *mob.get_mob_entity()
        .move_control
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = if multiplier == 0. {
        Box::new(MoveControl::default())
    } else {
        Box::new(AquaticMoveControl::new(multiplier, yaw_limit, lava))
    };
    true
}

unsafe extern "C" fn set_flight_control(
    raw: EntityRef,
    mode: u8,
    multiplier: f64,
    turn: i32,
    flag: bool,
) -> bool {
    use pumpkin_core::entity::ai::control::{
        MoveControlTrait, acceleration_flight_control::AccelerationFlightControl,
        flying_move_control::FlyingMoveControl,
    };
    // SAFETY: the entity handle is borrowed synchronously.
    let Some(base) =
        (unsafe { entity(raw) }).filter(|base| crate::mobs::registered_kind(*base).is_some())
    else {
        return false;
    };
    let Some(mob) = base.get_mob() else {
        return false;
    };
    let control: Box<dyn MoveControlTrait> = match mode {
        0 if (0..=180).contains(&turn) => Box::new(FlyingMoveControl::new(turn, flag)),
        1 if multiplier.is_finite() && (0. ..=8.).contains(&multiplier) => {
            Box::new(AccelerationFlightControl::new(multiplier, flag))
        }
        _ => return false,
    };
    *mob.get_mob_entity()
        .move_control
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = control;
    true
}

unsafe extern "C" fn move_control_has_wanted(raw: EntityRef) -> i32 {
    // SAFETY: the entity handle is borrowed synchronously.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return -1;
    };
    i32::from(
        mob.get_mob_entity()
            .move_control
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .has_wanted(),
    )
}

unsafe extern "C" fn set_climbing(raw: EntityRef, climbing: bool) -> bool {
    // SAFETY: the entity handle is borrowed synchronously.
    let Some(base) =
        (unsafe { entity(raw) }).filter(|base| crate::mobs::registered_kind(*base).is_some())
    else {
        return false;
    };
    let Some(mob) = base.get_mob() else {
        return false;
    };
    mob.get_mob_entity().set_forced_climbing(climbing);
    true
}

fn bounded_route(
    navigator: &mut dyn PathNavigationTrait,
    living: &pumpkin_core::entity::living::LivingEntity,
    query: abi::NavigationQuery,
) -> Option<(Path, abi::NavigationRoute)> {
    let target = finite(query.target)?;
    if query.max_nodes == 0
        || [target.x, target.y, target.z]
            .iter()
            .any(|axis| axis.abs() > 30_000_000.)
    {
        return None;
    }
    let world = living.entity.world.load();
    if !world.is_loaded(&BlockPos::floored_v(target)) {
        return None;
    }
    let path = navigator.preview_path(living, target, 0, query.avoid_water)?;
    let route = describe_bounded_path(&path, living.entity.width(), query.max_nodes)?;
    let [x, y, z] = route.endpoint.0;
    world
        .is_loaded(&BlockPos::floored_v(Vector3::new(x, y, z)))
        .then_some((path, route))
}

fn describe_bounded_path(path: &Path, width: f32, cap: u16) -> Option<abi::NavigationRoute> {
    let nodes = u16::try_from(path.get_node_count()).ok()?;
    if nodes == 0 || nodes > cap {
        return None;
    }
    let endpoint = path.get_entity_pos_at_node(width, usize::from(nodes - 1))?;
    Some(abi::NavigationRoute {
        nodes,
        endpoint: Vec3([endpoint.x, endpoint.y, endpoint.z]),
    })
}

unsafe extern "C" fn navigation_route(
    raw: EntityRef,
    query: abi::NavigationQuery,
    out: *mut abi::NavigationRoute,
) -> bool {
    // SAFETY: the entity and output are borrowed for this call.
    let (Some(mob), Some(out)) = (unsafe { mob(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let steered = mob.get_mob_entity().steered();
    let living = &steered.mob_entity().living_entity;
    let Some((_, route)) = bounded_route(&mut **steered.navigator(), living, query) else {
        return false;
    };
    *out = route;
    true
}

unsafe extern "C" fn follow_navigation_route(
    raw: EntityRef,
    query: abi::NavigationQuery,
    endpoint: Vec3,
    speed: f64,
) -> bool {
    // SAFETY: the entity is borrowed for this call.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return false;
    };
    if !speed.is_finite() || speed <= 0.0 {
        return false;
    }
    let steered = mob.get_mob_entity().steered();
    let living = &steered.mob_entity().living_entity;
    let mut navigator = steered.navigator();
    let Some((mut path, route)) = bounded_route(&mut **navigator, living, query) else {
        return false;
    };
    if route.endpoint != endpoint {
        return false;
    }
    path.prevent_recompute();
    navigator.move_to_path(Some(path), speed, living)
}

unsafe extern "C" fn random_ground_position(
    raw: EntityRef,
    horizontal: i32,
    vertical: i32,
    animal_preference: bool,
    out: *mut Vec3,
) -> bool {
    if !(0..=64).contains(&horizontal) || !(0..=64).contains(&vertical) {
        return false;
    }
    // SAFETY: the caller borrows the mob and output for this call.
    let (Some(mob), Some(out)) = (unsafe { mob(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let world = mob.get_entity().world.load();
    let target = default_random_pos::get_pos_with_score(mob, horizontal, vertical, |pos| {
        if !world.is_loaded(pos) {
            return f64::NEG_INFINITY;
        }
        f64::from(if animal_preference {
            default_walk_target_value(&world, pos)
        } else {
            mob.get_walk_target_value(pos)
        })
    });
    let Some(target) = target else { return false };
    *out = Vec3([target.x, target.y, target.z]);
    true
}

unsafe extern "C" fn random_ground_away(
    raw: EntityRef,
    horizontal: i32,
    vertical: i32,
    avoid: Vec3,
    out: *mut Vec3,
) -> bool {
    // SAFETY: the caller borrows the mob and output for this call.
    let (Some(mob), Some(out)) = (unsafe { mob(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    directional_ground(mob, out, horizontal, vertical, avoid, |mob, at| {
        default_random_pos::get_pos_away(mob, horizontal, vertical, at)
    })
}

unsafe extern "C" fn random_ground_toward(
    raw: EntityRef,
    horizontal: i32,
    vertical: i32,
    toward: Vec3,
    half_angle: f64,
    out: *mut Vec3,
) -> bool {
    if !(0.0..=std::f64::consts::PI).contains(&half_angle) {
        return false;
    }
    // SAFETY: the caller borrows the mob and output for this call.
    let (Some(mob), Some(out)) = (unsafe { mob(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    directional_ground(mob, out, horizontal, vertical, toward, |mob, at| {
        default_random_pos::get_pos_towards(mob, horizontal, vertical, at, half_angle)
    })
}

fn directional_ground(
    mob: &dyn Mob,
    out: &mut Vec3,
    horizontal: i32,
    vertical: i32,
    point: Vec3,
    sample: impl FnOnce(&dyn Mob, Vector3<f64>) -> Option<Vector3<f64>>,
) -> bool {
    if !(0..=64).contains(&horizontal)
        || !(0..=64).contains(&vertical)
        || !point.0.into_iter().all(|n| n.abs() <= 30_000_000.)
    {
        return false;
    }
    let [x, y, z] = point.0;
    let Some(pos) = sample(mob, Vector3::new(x, y, z)) else {
        return false;
    };
    let world = mob.get_entity().world.load();
    if !world.is_loaded(&BlockPos::floored_v(pos)) {
        return false;
    }
    *out = Vec3([pos.x, pos.y, pos.z]);
    true
}

unsafe extern "C" fn active_wooden_door(raw: EntityRef, out: *mut abi::Pos) -> bool {
    use pumpkin_core::entity::ai::goal::door_interact::DoorInteractGoal;
    // SAFETY: the callback borrows the live entity and the writable position.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(mob) = base
        .get_mob()
        .filter(|_| crate::mobs::registered_kind(base).is_some())
    else {
        return false;
    };
    if !mob
        .get_mob_entity()
        .steered()
        .navigator()
        .can_navigate_ground()
    {
        return false;
    }
    let mut door = DoorInteractGoal::new();
    // Native DoorInteract uses loaded state or air, never generating terrain.
    if !door.can_use(mob) || door.is_open(mob) {
        return false;
    }
    let pos = door.door_pos;
    if !base.get_entity().world.load().is_loaded(&pos) {
        return false;
    }
    *out = abi::Pos {
        x: pos.0.x,
        y: pos.0.y,
        z: pos.0.z,
    };
    true
}

unsafe extern "C" fn navigation_score(
    raw: EntityRef,
    pos: abi::Pos,
    out: *mut abi::NavigationScore,
) -> bool {
    // SAFETY: the caller borrows the mob and the output for this call.
    let (Some(mob), Some(out)) = (unsafe { mob(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let steered = mob.get_mob_entity().steered();
    let living = &steered.mob_entity().living_entity;
    let pos = crate::content::block_pos(pos);
    if !living.entity.world.load().is_loaded(&pos) {
        return false;
    }
    let preference = mob.get_walk_target_value(&pos);
    let mut nav = steered.navigator();
    let path_type = nav.get_path_type(living, pos);
    let malus = nav.get_pathfinding_malus(path_type);
    drop(nav);
    *out = abi::NavigationScore { preference, malus };
    true
}

unsafe extern "C" fn navigation_reaches(raw: EntityRef, target: Vec3, distance: f32) -> i32 {
    // SAFETY: the mob is borrowed for the callback.
    let (Some(mob), Some(target)) = (unsafe { mob(raw) }, finite(target)) else {
        return -1;
    };
    if !(0.0..=16.0).contains(&distance)
        || [target.x, target.y, target.z]
            .iter()
            .any(|axis| axis.abs() > 30_000_000.)
    {
        return -1;
    }
    let steered = mob.get_mob_entity().steered();
    let living = &steered.mob_entity().living_entity;
    let world = living.entity.world.load();
    if !world.is_loaded(&pumpkin_util::math::position::BlockPos::floored_v(target)) {
        return -1;
    }
    i32::from(
        steered
            .navigator()
            .can_reach_within(living, target, distance),
    )
}

unsafe extern "C" fn walk_to(raw: EntityRef, target: Vec3, speed: f64) -> bool {
    // SAFETY: the mob is live for the callback.
    let (Some(mob), Some(target)) = (unsafe { mob(raw) }, finite(target)) else {
        return false;
    };
    if !speed.is_finite() || speed <= 0.0 {
        return false;
    }
    let steered = mob.get_mob_entity().steered();
    let position = steered.mob_entity().living_entity.entity.pos.load();
    steered
        .navigator()
        .set_progress(NavigatorGoal::new(position, target, speed));
    true
}

unsafe extern "C" fn stop(raw: EntityRef) {
    // SAFETY: the mob is live for the callback.
    if let Some(mob) = unsafe { mob(raw) } {
        mob.get_mob_entity().steered().navigator().stop();
    }
}

unsafe extern "C" fn navigating(raw: EntityRef) -> bool {
    // SAFETY: the mob is live for the callback.
    unsafe { mob(raw) }.is_some_and(|mob| !mob.get_mob_entity().steered().navigator().is_idle())
}

unsafe extern "C" fn look_at(raw: EntityRef, position: Vec3) -> bool {
    // SAFETY: the mob is live for the callback.
    let (Some(mob), Some(at)) = (unsafe { mob(raw) }, finite(position)) else {
        return false;
    };
    mob.get_mob_entity()
        .look_control
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .look_at(mob, at.x, at.y, at.z);
    let steered = mob.get_mob_entity().steered();
    if let Some(vehicle) = steered.vehicle().and_then(EntityBase::get_mob) {
        vehicle
            .get_mob_entity()
            .look_control
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .look_at(vehicle, at.x, at.y, at.z);
    }
    true
}

unsafe extern "C" fn prepare_horse(raw: EntityRef, owner: *const [u8; 16]) -> bool {
    if owner.is_null() {
        return false;
    }
    // SAFETY: the caller passes a readable UUID for this call.
    let owner = uuid::Uuid::from_bytes(unsafe { *owner });
    // SAFETY: the horse is live for the callback.
    unsafe { mob(raw) }
        .and_then(Mob::as_abstract_horse)
        .is_some_and(|horse| horse.tame_and_saddle_for((!owner.is_nil()).then_some(owner)))
}

unsafe extern "C" fn strafe(raw: EntityRef, forward: f32, sideways: f32) -> bool {
    if !forward.is_finite() || !sideways.is_finite() {
        return false;
    }
    // SAFETY: the mob is live for the callback.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return false;
    };
    mob.get_mob_entity()
        .steered()
        .move_control()
        .strafe(forward, sideways);
    true
}

unsafe extern "C" fn set_aggressive(raw: EntityRef, aggressive: bool) -> bool {
    // SAFETY: the mob is live for the callback.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return false;
    };
    mob.get_mob_entity().set_attacking(aggressive);
    true
}

unsafe extern "C" fn can_see(raw: EntityRef, target: EntityRef) -> bool {
    // SAFETY: both entities are live for the callback.
    let (Some(mob), Some(target)) = (unsafe { mob(raw) }, unsafe { entity(target) }) else {
        return false;
    };
    mob.has_line_of_sight(target.get_entity())
}

unsafe extern "C" fn eye_visibility(raw: EntityRef, target: EntityRef) -> bool {
    // SAFETY: both exact entities are borrowed by the caller.
    let (Some(observer), Some(other)) = (unsafe { entity(raw) }, unsafe { entity(target) }) else {
        return false;
    };
    let (observer, other) = (observer.get_entity(), other.get_entity());
    std::sync::Arc::ptr_eq(&observer.world.load_full(), &other.world.load_full())
        && observer.has_line_of_sight(other)
}

unsafe extern "C" fn start_target_goal(raw: EntityRef, key: u64) -> bool {
    // SAFETY: the mob is borrowed for the callback.
    unsafe { mob(raw) }.is_some_and(|mob| {
        mob.get_mob_entity()
            .target_selector
            .try_start_target(mob, key)
    })
}

unsafe extern "C" fn set_target(raw_world: WorldRef, raw: EntityRef, target: i32) -> bool {
    // SAFETY: the world and the mob are live for the callback.
    let (Some(world), Some(mob)) = (unsafe { world(raw_world) }, unsafe { mob(raw) }) else {
        return false;
    };
    let target = if target < 0 {
        None
    } else {
        match world.get_entity_by_id(target) {
            Some(found) if found.get_entity().entity_id != mob.get_entity().entity_id => {
                Some(found)
            }
            _ => return false,
        }
    };
    mob.try_apply_mob_target(target)
}

unsafe extern "C" fn target(raw: EntityRef) -> i32 {
    // SAFETY: the mob is live for the callback.
    unsafe { mob(raw) }
        .and_then(|mob| mob.get_mob_entity().get_target())
        .map_or(-1, |t| t.get_entity().entity_id)
}

unsafe extern "C" fn last_hurt_by(raw: EntityRef, timestamp: *mut i32) -> i32 {
    // SAFETY: the mob is live for the callback.
    let Some(living) = (unsafe { entity(raw) }).and_then(EntityBase::get_living_entity) else {
        return -1;
    };
    let Some(id) = living.get_last_hurt_by_mob_id() else {
        return -1;
    };
    // SAFETY: a non-null timestamp is writable for the call.
    if let Some(out) = unsafe { timestamp.as_mut() } {
        *out = living.get_last_hurt_by_mob_timestamp();
    }
    id
}

unsafe extern "C" fn attack(raw_world: WorldRef, raw: EntityRef, target: i32, amount: f32) -> bool {
    // SAFETY: the world and attacker are borrowed for this synchronous call.
    unsafe { mob_attack(raw_world, raw, target, amount, false) }
}

unsafe extern "C" fn clear_retaliation(raw: EntityRef) -> bool {
    // SAFETY: the entity handle is borrowed for the synchronous call.
    let Some(mob) = (unsafe { mob(raw) }) else {
        return false;
    };
    mob.get_mob_entity()
        .living_entity
        .set_last_hurt_by_mob(None);
    true
}

unsafe extern "C" fn attack_equipped(
    raw_world: WorldRef,
    raw: EntityRef,
    target: i32,
    amount: f32,
) -> bool {
    // SAFETY: the world and attacker are borrowed for this synchronous call.
    unsafe { mob_attack(raw_world, raw, target, amount, true) }
}

unsafe fn mob_attack(
    raw_world: WorldRef,
    raw: EntityRef,
    target: i32,
    amount: f32,
    equipped: bool,
) -> bool {
    use pumpkin_core::enchantment::helper::EnchantmentHelper;
    // SAFETY: the world and the mob are live for the callback.
    let (Some(world), Some(attacker)) = (unsafe { world(raw_world) }, unsafe { entity(raw) })
    else {
        return false;
    };
    if !amount.is_finite() || target == attacker.get_entity().entity_id {
        return false;
    }
    let Some(target) = world.get_entity_by_id(target) else {
        return false;
    };
    let equipped = attacker.get_living_entity().filter(|_| equipped);
    let weapon = equipped.map(|living| living.held_item(attacker));
    let amount = weapon.as_ref().map_or(amount, |weapon| {
        EnchantmentHelper::modify_damage_against(
            weapon,
            f64::from(amount),
            Some(target.get_entity().entity_type),
        ) as f32
    });
    if !amount.is_finite()
        || !target.damage_with_context(
            target.as_ref(),
            amount,
            DamageType::MOB_ATTACK,
            None,
            Some(attacker),
            Some(attacker),
        )
    {
        return false;
    }
    if let (Some(weapon), Some(living)) = (&weapon, equipped) {
        let knockback = EnchantmentHelper::modify_knockback(
            weapon,
            living.get_attribute_value(&pumpkin_data::attributes::Attributes::ATTACK_KNOCKBACK)
                as f32,
        );
        pumpkin_core::entity::cause_extra_knockback(
            attacker.get_entity(),
            target.as_ref(),
            f64::from(knockback) * 0.5,
            amount,
        );
        EnchantmentHelper::on_post_attack(
            attacker,
            target.as_ref(),
            weapon,
            DamageType::MOB_ATTACK,
        );
    }
    true
}
