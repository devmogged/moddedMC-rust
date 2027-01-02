//! `moddedmc:equipment`: hooks for content items a player wears or holds.
use std::{
    collections::{HashMap, HashSet},
    ptr,
    sync::{Arc, Mutex, OnceLock},
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::{
    entity::{
        EntityBase,
        living::{
            EquipmentDropActorKind, ItemBlockingHit, ItemBlockingResult, LivingEntity,
            install_equipment_drop_actor_policy, install_equipment_drop_hook,
            install_equipment_drop_policy, install_item_blocking_hook,
        },
        mob::conversion::install_equipment_conversion_hook,
        mob::equipment::{RegionalDifficulty, install_spawn_equipment_hook},
        mob::spawn::{EntitySpawnReason, install_mob_spawn_hook},
        player::Player,
    },
    plugin::{
        BoxFuture, Cancellable, EventRwHandler,
        api::events::entity::entity_damage::EntityDamageEvent,
    },
    server::Server,
    world::{
        World,
        loot::{LootContextParameters, generate_loot_from_handle},
    },
};
use pumpkin_data::data_component_impl::{EquipmentSlot, EquippableImpl};
use pumpkin_data::entity::EntityType;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::Taggable;
use pumpkin_inventory::player::player_inventory::{EquipmentProfile, install_equipment_admission};
use pumpkin_nbt::Nbt;
use pumpkin_util::Hand;

use crate::{lock, native};

/// Expose default slots to recipes after all mods have registered their items.
/// A stack's component patch is handled separately by the crafting finisher.
pub fn install_slot_tags(custom: impl Iterator<Item = u16>) -> std::io::Result<()> {
    let mut tags = HashMap::<String, Vec<String>>::new();
    for item in (0..Item::VANILLA_COUNT)
        .chain(custom)
        .filter_map(Item::from_id)
    {
        let stack = ItemStack::new(1, item);
        let Some(equipment) = stack.get_data_component::<EquippableImpl>() else {
            continue;
        };
        tags.entry(format!("moddedmc:equippable/{}", equipment.slot.to_name()))
            .or_default()
            .push(item.identifier().into_owned());
    }
    for items in tags.values_mut() {
        items.sort_unstable();
        items.dedup();
    }
    if !pumpkin_core::data::datapack::install_builtin_item_tags(tags) {
        return Err(std::io::Error::other("repeated item slot tag registration"));
    }
    Ok(())
}

pub static HAND_WEAR: abi::PlayerHandWearV1 = abi::PlayerHandWearV1 {
    size: size_of::<abi::PlayerHandWearV1>(),
    damage: damage_hand,
};

unsafe extern "C" fn damage_hand(
    raw: abi::EntityRef,
    main_hand: bool,
    expected: Str,
    amount: u32,
) -> bool {
    if !(1..=1024).contains(&amount) || !(1..=abi::MAX_STACK_BYTES).contains(&expected.len) {
        return false;
    }
    // SAFETY: the entity and canonical stack snapshot are borrowed during this call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if crate::interaction::has_staged_hand_use(player) {
        return false;
    }
    let (hand, slot) = if main_hand {
        (Hand::Right, EquipmentSlot::MAIN_HAND)
    } else {
        (Hand::Left, EquipmentSlot::OFF_HAND)
    };
    let Some(stack) = player.inventory.get_stack_in_hand(hand).to_nbt() else {
        return false;
    };
    // SAFETY: the caller lends expected for the duration of the call.
    if Nbt::from(stack).write_canonical().as_ref() != unsafe { expected.bytes() } {
        return false;
    }
    player.damage_item_in_slot(&slot, amount as i32)
}

pub static EQUIPMENT: abi::EquipmentV1 = abi::EquipmentV1 {
    size: size_of::<abi::EquipmentV1>(),
    on_worn_hurt,
    on_weapon_hit,
    worn_armor,
    on_successful_weapon_hit,
    living_armor,
    stack_slot,
    stack_prevents_armor_change,
    living_held_item,
    living_held_stack,
    set_living_equipment,
    start_living_use,
    stop_living_use,
    swing_living_arm,
    living_use_state,
    on_spawn_equipment,
    roll_spawn_equipment,
    on_vanilla_spawn,
    living_use_details,
    on_blocking_hit,
    attack_strength,
    damage_after_absorb,
    on_blocking_hurt,
    on_causing_weapon_hurt,
    blocking_use_duration,
    player_attack_aimed,
    player_stack_cooldown: crate::entities::player_stack_cooldown,
    damage_active_shield,
    on_death_drop,
    regional_difficulty,
    on_blocking_hit_with_damage,
    on_equipment_drop,
    on_equipment_conversion,
    inherit_max_health,
    disable_active_shield,
    record_held_item_use,
    powder_snow_boot_marker,
    on_player_equipment_admission,
    living_slot_stack,
    wear_armor_slot,
    on_successful_weapon_wear,
    on_equipment_drop_actor,
};

unsafe extern "C" fn powder_snow_boot_marker(reg: Reg, marker: Str) -> i32 {
    if marker.len == 0 || marker.len > 128 || marker.ptr.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the caller borrows the staging registry and bounded marker for this call.
    let (stage, marker) = unsafe { (native::staging(reg), marker.str()) };
    if marker.contains(char::is_control) {
        return code::INVALID_DEFINITION;
    }
    stage
        .equipment
        .push((marker.into(), Hook::PowderSnowBootMarker));
    code::OK
}

unsafe extern "C" fn player_attack_aimed(raw: abi::EntityRef, bonus_reach: f32) -> bool {
    use pumpkin_util::math::vector3::Vector3;
    use pumpkin_world::clip::{ClipBlock, ClipContext, ClipFluid};

    // SAFETY: the player is borrowed for this synchronous call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if player.is_spectator() || !player.living_entity.is_alive() || !bonus_reach.is_finite() {
        return false;
    }
    let reach = (if player.is_creative() { 5.0 } else { 4.5 }) + f64::from(bonus_reach);
    if !(0.0..=256.0).contains(&reach) {
        return false;
    }
    let source = player.get_entity();
    let eye = player.eye_position();
    let end = eye
        + Vector3::rotation_vector(f64::from(source.pitch.load()), f64::from(source.yaw.load()))
            * reach;
    let world = player.world();
    let block = world.clip(&ClipContext::new(
        eye,
        end,
        ClipBlock::Outline,
        ClipFluid::None,
    ));
    let end = if block.is_miss { end } else { block.location };
    let Some((target, _, _)) =
        world
            .ray_trace_entities(eye, end)
            .into_iter()
            .find(|(target, _, _)| {
                target.can_hit()
                    && !target.is_spectator()
                    && !player.is_passenger_of_same_vehicle(target.as_ref())
            })
    else {
        return false;
    };
    if !target
        .get_living_entity()
        .is_some_and(LivingEntity::is_alive)
    {
        return false;
    }
    player.attack(&target);
    true
}

unsafe extern "C" fn damage_after_absorb(
    target: abi::EntityRef,
    attacker: abi::EntityRef,
    damage_type: Str,
    damage: f32,
    absorption_after: *mut f32,
) -> f32 {
    use pumpkin_data::{Enchantment, attributes::Attributes, damage::DamageType, tag};

    if !damage.is_finite() || damage < 0.0 {
        return f32::NAN;
    }
    // SAFETY: handles, source key and output are borrowed for this synchronous call.
    let (Some(target), attacker, key, Some(absorption_after)) = (unsafe {
        (
            crate::content::entity(target),
            crate::content::entity(attacker),
            damage_type.str(),
            absorption_after.as_mut(),
        )
    }) else {
        return f32::NAN;
    };
    let (Some(living), Some(server)) = (
        target.get_living_entity(),
        target.get_entity().world.load().server.upgrade(),
    ) else {
        return f32::NAN;
    };
    let Some(source) = server
        .datapack_manager
        .get_damage_type(key)
        .or_else(|| DamageType::from_name(key.strip_prefix("minecraft:").unwrap_or(key)))
    else {
        return f32::NAN;
    };
    let absorption = living.get_absorption();
    *absorption_after = absorption;
    if damage == 0.0
        || target.get_entity().is_invulnerable_to(&source, attacker)
        || target.get_player().is_some_and(Player::is_creative)
    {
        return 0.0;
    }
    let damage = if source.has_tag(&tag::DamageType::MINECRAFT_BYPASSES_ARMOR) {
        damage
    } else {
        let breach = attacker
            .and_then(|base| held_stack(base, true))
            .map_or(0, |stack| {
                stack.get_enchantment_level(&Enchantment::BREACH).max(0) as u32
            });
        let armor = living.get_attribute_value(&Attributes::ARMOR).floor() as f32;
        let toughness = living.get_attribute_value(&Attributes::ARMOR_TOUGHNESS) as f32;
        let effective_armor = (armor - damage / (2.0 + toughness / 4.0))
            .max(armor * 0.2)
            .min(20.0);
        let mut effectiveness = 1.0;
        if breach > 0 {
            Enchantment::BREACH.modify_armor_effectiveness(breach as i32, &mut effectiveness);
        }
        damage * (1.0 - effective_armor / 25.0 * effectiveness.clamp(0.0, 1.0))
    };
    let damage = living.get_damage_after_magic_absorb(damage, &source, target, attacker);
    let remaining = (damage - absorption).max(0.0);
    *absorption_after = (absorption - (damage - remaining)).max(0.0);
    if *absorption_after != absorption {
        living.set_absorption(*absorption_after);
    }
    remaining
}

unsafe extern "C" fn damage_active_shield(raw: abi::EntityRef, amount: u32) -> bool {
    // SAFETY: the entity handle is live for the current call.
    let (Some(player), Ok(amount)) = (
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player),
        i32::try_from(amount),
    ) else {
        return false;
    };
    let living = &player.living_entity;
    let Some((hand, held)) = active_player_shield(player) else {
        return false;
    };
    player.increment_stat(
        pumpkin_data::statistic::StatisticCategory::Used,
        i32::from(held.item.id),
        1,
    );
    let slot = if hand == Hand::Left {
        EquipmentSlot::OFF_HAND
    } else {
        EquipmentSlot::MAIN_HAND
    };
    if player.damage_item_in_slot(&slot, amount) {
        let updated = player.inventory.get_stack_in_hand(hand);
        if updated.is_empty() || updated.item.id != held.item.id {
            living.clear_active_hand();
        } else {
            *lock(&living.item_in_use) = Some(updated);
        }
    }
    true
}

fn active_player_shield(player: &Player) -> Option<(Hand, ItemStack)> {
    let living = &player.living_entity;
    let hand = active_hand(living)?;
    let stack = player.inventory.get_stack_in_hand(hand);
    (!stack.is_empty()
        && stack
            .get_data_component::<pumpkin_data::data_component_impl::BlocksAttacksImpl>()
            .is_some()
        && lock(&living.item_in_use)
            .as_ref()
            .is_some_and(|active| stack.are_items_and_components_equal(active)))
    .then_some((hand, stack))
}

unsafe extern "C" fn disable_active_shield(raw: abi::EntityRef, ticks: u32) -> bool {
    // SAFETY: the player is borrowed for this call.
    let (Some(player), Ok(ticks)) = (
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player),
        i32::try_from(ticks),
    ) else {
        return false;
    };
    disable_blocking_player(player, ticks)
}

pub fn disable_blocking_player(player: &Player, ticks: i32) -> bool {
    let living = &player.living_entity;
    let Some((_, stack)) = active_player_shield(player).filter(|_| ticks > 0) else {
        return false;
    };
    let group = stack
        .get_use_cooldown()
        .and_then(|cooldown| cooldown.cooldown_group.clone())
        .unwrap_or_else(|| stack.item.registry_key.to_string());
    player.start_cooldown(group, ticks);
    living.clear_active_hand();
    let position = living.entity.pos.load();
    let world = living.entity.world.load();
    if let Some(sound) = stack
        .get_data_component::<pumpkin_data::data_component_impl::BlocksAttacksImpl>()
        .and_then(|blocking| blocking.disabled_sound.as_ref())
    {
        world.play_sound_event(
            sound,
            pumpkin_data::sound::SoundCategory::Players,
            &position,
        );
    }
    world.play_bedrock_level_sound("item.shield.break", &position, 0);
    true
}

unsafe extern "C" fn record_held_item_use(raw: abi::EntityRef, id: Str, stat: bool) -> bool {
    use pumpkin_core::entity::player::advancement::trigger::AdvancementTrigger;

    // SAFETY: the identifier is borrowed for this call.
    let id = unsafe { id.str() };
    // SAFETY: the entity is borrowed for this call.
    let (Some(player), Some(item)) = (
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player),
        Item::from_registry_key(id.strip_prefix("minecraft:").unwrap_or(id)),
    ) else {
        return false;
    };
    if ![Hand::Right, Hand::Left].into_iter().any(|hand| {
        let held = player.inventory.get_stack_in_hand(hand);
        !held.is_empty() && held.item.id == item.id
    }) {
        return false;
    }
    let key = item.registry_key;
    let item_id = if key.contains(':') {
        key.to_owned()
    } else {
        format!("minecraft:{key}")
    };
    player.trigger_advancement(AdvancementTrigger::ConsumeItem { item_id });
    if stat {
        player.increment_stat(
            pumpkin_data::statistic::StatisticCategory::Used,
            i32::from(item.id),
            1,
        );
    }
    true
}

unsafe extern "C" fn attack_strength(raw: abi::EntityRef) -> f64 {
    // SAFETY: the entity handle is live for the current call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return -1.0;
    };
    let Some(server) = player.world().server.upgrade() else {
        return -1.0;
    };
    let speed = player
        .living_entity
        .get_attribute_value(&pumpkin_data::attributes::Attributes::ATTACK_SPEED);
    player.get_attack_cooldown_progress(f64::from(server.basic_config.tps), 0.0, speed)
}

unsafe extern "C" fn stack_prevents_armor_change(raw: Str) -> i32 {
    crate::stacks::read_stack(raw)
        .filter(|stack| !stack.is_empty())
        .map_or(-1, |stack| i32::from(stack.has_prevent_armor_change()))
}

unsafe extern "C" fn stack_slot(raw: Str) -> i32 {
    let Some(stack) = crate::stacks::read_stack(raw) else {
        return -1;
    };
    if stack.is_empty() {
        return -1;
    }
    pumpkin_core::entity::mob::equipment::get_equipment_slot_for_item(&stack).get_slot_index()
}

#[derive(Clone, Copy)]
pub enum BlockingItemHook {
    Legacy(abi::BlockingHitFn),
    WithDamage(abi::BlockingHitWithDamageFn),
}

#[derive(Clone, Copy)]
pub enum Hook {
    Worn(abi::WornHurtFn),
    Weapon(abi::WeaponHitFn),
    SuccessfulWeapon(abi::SuccessfulWeaponHitFn),
    SuccessfulWeaponWear(abi::SuccessfulWeaponWearFn),
    Blocking(abi::BlockingHurtFn),
    CausingWeapon(abi::WeaponHitFn),
    BlockingDuration(i32),
    Spawn(abi::SpawnEquipmentFn),
    VanillaSpawn(abi::VanillaSpawnFn),
    BlockingItem(BlockingItemHook),
    BlockingMob(abi::BlockingHitFn),
    EquipmentDrop(abi::EquipmentDropFn),
    EquipmentDropChance(abi::EquipmentDropChanceFn),
    EquipmentDropActorChance(abi::EquipmentDropActorChanceFn),
    EquipmentConversion(abi::EquipmentConversionFn),
    PowderSnowBootMarker,
    PlayerAdmission(abi::PlayerEquipmentAdmissionFn),
}

#[derive(Default)]
struct Hooks {
    worn: HashMap<String, abi::WornHurtFn>,
    weapon: HashMap<String, abi::WeaponHitFn>,
    successful_weapon: HashMap<String, abi::SuccessfulWeaponHitFn>,
    successful_weapon_wear: HashMap<String, abi::SuccessfulWeaponWearFn>,
    blocking: HashMap<String, abi::BlockingHurtFn>,
    causing_weapon: HashMap<String, abi::WeaponHitFn>,
    spawn: HashMap<String, Vec<abi::SpawnEquipmentFn>>,
    vanilla_spawn: HashMap<String, Vec<abi::VanillaSpawnFn>>,
    spawn_types: HashSet<u16>,
    blocking_item: HashMap<String, BlockingItemHook>,
    blocking_mob: HashMap<String, abi::BlockingHitFn>,
    equipment_drop: HashMap<String, abi::EquipmentDropFn>,
    equipment_drop_chance: HashMap<String, abi::EquipmentDropChanceFn>,
    equipment_drop_actor_chance: HashMap<String, abi::EquipmentDropActorChanceFn>,
    equipment_conversion: HashMap<String, abi::EquipmentConversionFn>,
    player_admission: HashMap<String, abi::PlayerEquipmentAdmissionFn>,
}

static HOOKS: Mutex<Option<Hooks>> = Mutex::new(None);
static EQUIPMENT_DROP_ACTOR_POLICY_READY: OnceLock<bool> = OnceLock::new();

fn install_actor_policy_once(state: &OnceLock<bool>, install: impl FnOnce() -> bool) -> bool {
    *state.get_or_init(install)
}

fn actor_policy_ready() -> bool {
    install_actor_policy_once(&EQUIPMENT_DROP_ACTOR_POLICY_READY, || {
        install_equipment_drop_actor_policy(equipment_drop_actor_chance)
    })
}

fn duplicate_item_hook(id: &str, staged: Hook, item: &str, hook: Hook) -> bool {
    id == item
        && matches!(
            (staged, hook),
            (Hook::Worn(_), Hook::Worn(_))
                | (Hook::Weapon(_), Hook::Weapon(_))
                | (
                    Hook::SuccessfulWeapon(_) | Hook::SuccessfulWeaponWear(_),
                    Hook::SuccessfulWeapon(_) | Hook::SuccessfulWeaponWear(_)
                )
                | (Hook::Blocking(_), Hook::Blocking(_))
                | (Hook::CausingWeapon(_), Hook::CausingWeapon(_))
                | (Hook::BlockingDuration(_), Hook::BlockingDuration(_))
                | (Hook::BlockingItem(_), Hook::BlockingItem(_))
                | (Hook::EquipmentDrop(_), Hook::EquipmentDrop(_))
                | (
                    Hook::EquipmentDropChance(_) | Hook::EquipmentDropActorChance(_),
                    Hook::EquipmentDropChance(_) | Hook::EquipmentDropActorChance(_)
                )
                | (Hook::EquipmentConversion(_), Hook::EquipmentConversion(_))
                | (Hook::PlayerAdmission(_), Hook::PlayerAdmission(_))
        )
}

fn stage_item_hook(
    staged: &mut Vec<(String, Hook)>,
    owned: bool,
    item: &str,
    hook: Hook,
    actor_ready: impl FnOnce() -> bool,
) -> i32 {
    if !owned {
        return code::INVALID_DEFINITION;
    }
    if staged
        .iter()
        .any(|(id, previous)| duplicate_item_hook(id, *previous, item, hook))
    {
        return code::DUPLICATE_ID;
    }
    // An actor-aware registration is not successful unless its native dispatch
    // was installed exactly once. A collision stays a refusal, not a map entry.
    if matches!(hook, Hook::EquipmentDropActorChance(_)) && !actor_ready() {
        return code::INVALID_DEFINITION;
    }
    staged.push((item.to_owned(), hook));
    code::OK
}

/// Stage `hook` for one of the registering mod's own content items.
unsafe fn stage(reg: Reg, item: Str, hook: Hook) -> i32 {
    // SAFETY: the host owns staging and the item id is borrowed for this call.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    let owned = staging.content_items.iter().any(|entry| entry.id == item)
        || matches!(hook, Hook::PlayerAdmission(_)) && crate::content::staged_item(staging, item);
    stage_item_hook(
        &mut staging.equipment,
        owned,
        item,
        hook,
        actor_policy_ready,
    )
}

unsafe extern "C" fn on_worn_hurt(reg: Reg, item: Str, callback: abi::WornHurtFn) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::Worn(callback)) }
}

unsafe extern "C" fn on_player_equipment_admission(
    reg: Reg,
    item: Str,
    callback: abi::PlayerEquipmentAdmissionFn,
) -> i32 {
    // SAFETY: the registration and item are borrowed by the caller.
    unsafe { stage(reg, item, Hook::PlayerAdmission(callback)) }
}

fn player_equipment_admission(
    profile: Option<&EquipmentProfile>,
    stack: &ItemStack,
    slot: &EquipmentSlot,
) -> Option<bool> {
    let callback = lock(&HOOKS)
        .as_ref()?
        .player_admission
        .get(stack.item.registry_key)
        .copied()?;
    let Some(saved) = stack
        .to_nbt()
        .map(|tag| Nbt::from(tag).write_canonical())
        .filter(|bytes| bytes.len() <= abi::MAX_STACK_BYTES)
    else {
        return Some(false);
    };
    let (name, uuid) = profile.map_or((Str::EMPTY, ptr::null()), |profile| {
        (
            Str::from(profile.name.as_str()),
            ptr::from_ref(&profile.uuid),
        )
    });
    // SAFETY: the profile and saved stack are borrowed for the pure synchronous callback.
    Some(unsafe { callback(name, uuid, Str::new(&saved), slot.get_slot_index()) })
}

unsafe extern "C" fn on_weapon_hit(reg: Reg, item: Str, callback: abi::WeaponHitFn) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::Weapon(callback)) }
}

unsafe extern "C" fn on_equipment_drop(
    reg: Reg,
    item: Str,
    callback: abi::EquipmentDropChanceFn,
) -> i32 {
    // SAFETY: forwarded from the registering caller.
    unsafe { stage(reg, item, Hook::EquipmentDropChance(callback)) }
}

unsafe extern "C" fn on_equipment_drop_actor(
    reg: Reg,
    item: Str,
    callback: abi::EquipmentDropActorChanceFn,
) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::EquipmentDropActorChance(callback)) }
}

unsafe extern "C" fn on_equipment_conversion(
    reg: Reg,
    item: Str,
    callback: abi::EquipmentConversionFn,
) -> i32 {
    // SAFETY: registration and item ID are borrowed for this call.
    unsafe { stage(reg, item, Hook::EquipmentConversion(callback)) }
}

unsafe extern "C" fn inherit_max_health(
    source: abi::EntityRef,
    target: abi::EntityRef,
    id: Str,
) -> bool {
    use pumpkin_data::attributes::Attributes;

    if id.len == 0 || id.len > 256 || id.ptr.is_null() {
        return false;
    }
    // SAFETY: the two entity handles and id are borrowed synchronously.
    let (Some(source), Some(target), id) = (unsafe {
        (
            crate::content::entity(source),
            crate::content::entity(target),
            id.str(),
        )
    }) else {
        return false;
    };
    let (Some(source), Some(target)) = (
        source.get_mob().and_then(EntityBase::get_living_entity),
        target.get_mob().and_then(EntityBase::get_living_entity),
    ) else {
        return false;
    };
    let attribute = &Attributes::MAX_HEALTH;
    let modifier = {
        let attributes = source
            .attributes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        attributes.get(&attribute.id).and_then(|instance| {
            if !instance.permanent_modifiers.iter().any(|name| name == id) {
                return None;
            }
            instance
                .modifiers
                .iter()
                .find(|modifier| modifier.id == id)
                .cloned()
        })
    };
    let Some(modifier) = modifier else {
        return false;
    };
    if target
        .attributes
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&attribute.id)
        .is_none_or(|instance| instance.modifiers.iter().any(|modifier| modifier.id == id))
    {
        return false;
    }
    let ratio = (source.health.load() / source.get_max_health()).clamp(0.0, 1.0);
    if !ratio.is_finite()
        || !target.set_named_attribute_modifier(
            attribute,
            id,
            modifier.amount,
            modifier.operation,
            true,
        )
    {
        return false;
    }
    target.set_health(target.get_max_health() * ratio);
    true
}

unsafe extern "C" fn on_blocking_hurt(reg: Reg, item: Str, callback: abi::BlockingHurtFn) -> i32 {
    // SAFETY: forwarded from the registering caller.
    unsafe { stage(reg, item, Hook::Blocking(callback)) }
}

unsafe extern "C" fn on_causing_weapon_hurt(
    reg: Reg,
    item: Str,
    callback: abi::WeaponHitFn,
) -> i32 {
    // SAFETY: forwarded from the registering caller.
    unsafe { stage(reg, item, Hook::CausingWeapon(callback)) }
}

unsafe extern "C" fn blocking_use_duration(reg: Reg, item: Str, ticks: i32) -> i32 {
    if ticks < 0 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: forwarded from the registering caller.
    unsafe { stage(reg, item, Hook::BlockingDuration(ticks)) }
}

unsafe extern "C" fn on_successful_weapon_hit(
    reg: Reg,
    item: Str,
    callback: abi::SuccessfulWeaponHitFn,
) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::SuccessfulWeapon(callback)) }
}

unsafe extern "C" fn on_successful_weapon_wear(
    reg: Reg,
    item: Str,
    callback: abi::SuccessfulWeaponWearFn,
) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::SuccessfulWeaponWear(callback)) }
}

unsafe extern "C" fn on_blocking_hit_with_damage(
    reg: Reg,
    item: Str,
    callback: abi::BlockingHitWithDamageFn,
) -> i32 {
    // SAFETY: the registration and item ID are borrowed for this call.
    unsafe {
        stage(
            reg,
            item,
            Hook::BlockingItem(BlockingItemHook::WithDamage(callback)),
        )
    }
}

unsafe extern "C" fn on_blocking_hit(
    reg: Reg,
    id: Str,
    defending_mob: bool,
    callback: abi::BlockingHitFn,
) -> i32 {
    if !defending_mob {
        // SAFETY: this registration and its item ID are borrowed for this call.
        return unsafe {
            stage(
                reg,
                id,
                Hook::BlockingItem(BlockingItemHook::Legacy(callback)),
            )
        };
    }
    // SAFETY: this registration and its mob ID are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    if !crate::mobs::staged_mob(&staging.mobs, id) {
        return code::INVALID_DEFINITION;
    }
    if staging
        .equipment
        .iter()
        .any(|(key, hook)| key == id && matches!(hook, Hook::BlockingMob(_)))
    {
        return code::DUPLICATE_ID;
    }
    staging
        .equipment
        .push((id.to_owned(), Hook::BlockingMob(callback)));
    code::OK
}

unsafe extern "C" fn on_spawn_equipment(
    reg: Reg,
    kind: Str,
    callback: abi::SpawnEquipmentFn,
) -> i32 {
    // SAFETY: the host owns staging and the type ID is borrowed for this call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(kind) = kind
        .strip_prefix("minecraft:")
        .and_then(EntityType::from_name)
        .filter(|kind| kind.mob)
    else {
        return code::INVALID_DEFINITION;
    };
    let key = kind.registry_key();
    if staging
        .equipment
        .iter()
        .any(|(kind, hook)| kind == key && matches!(hook, Hook::Spawn(_)))
    {
        return code::DUPLICATE_ID;
    }
    staging
        .equipment
        .push((key.to_owned(), Hook::Spawn(callback)));
    code::OK
}

fn spawn_equipment(world: &World, base: &dyn EntityBase, roll: &mut dyn FnMut() -> f32) {
    let key = base.get_entity().entity_type.registry_key();
    let callbacks = lock(&HOOKS)
        .as_ref()
        .and_then(|hooks| hooks.spawn.get(key).cloned());
    if let Some(callbacks) = callbacks {
        for callback in callbacks {
            // SAFETY: the world and mob are borrowed until the synchronous callback returns.
            unsafe {
                callback(
                    ptr::from_ref(world).cast(),
                    ptr::from_ref(&base).cast(),
                    roll(),
                );
            }
        }
    }
}

unsafe extern "C" fn on_vanilla_spawn(reg: Reg, kind: Str, callback: abi::VanillaSpawnFn) -> i32 {
    // SAFETY: registration and kind are borrowed for this call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(kind) = kind
        .strip_prefix("minecraft:")
        .and_then(EntityType::from_name)
        .filter(|kind| kind.mob)
    else {
        return code::INVALID_DEFINITION;
    };
    let key = kind.registry_key();
    if staging
        .equipment
        .iter()
        .any(|(kind, hook)| kind == key && matches!(hook, Hook::VanillaSpawn(_)))
    {
        return code::DUPLICATE_ID;
    }
    staging
        .equipment
        .push((key.to_owned(), Hook::VanillaSpawn(callback)));
    code::OK
}

pub const fn spawn_reason(reason: EntitySpawnReason) -> u32 {
    use abi::vanilla_spawn_reason as value;
    match reason {
        EntitySpawnReason::Natural => value::NATURAL,
        EntitySpawnReason::ChunkGeneration(_) => value::CHUNK_GENERATION,
        EntitySpawnReason::Spawner => value::SPAWNER,
        EntitySpawnReason::Structure => value::STRUCTURE,
        EntitySpawnReason::Breeding => value::BREEDING,
        EntitySpawnReason::MobSummoned => value::MOB_SUMMONED,
        EntitySpawnReason::Jockey => value::JOCKEY,
        EntitySpawnReason::Event => value::EVENT,
        EntitySpawnReason::Conversion => value::CONVERSION,
        EntitySpawnReason::Reinforcement => value::REINFORCEMENT,
        EntitySpawnReason::Triggered => value::TRIGGERED,
        EntitySpawnReason::Bucket => value::BUCKET,
        EntitySpawnReason::SpawnItemUse => value::SPAWN_ITEM_USE,
        EntitySpawnReason::Command => value::COMMAND,
        EntitySpawnReason::Dispenser => value::DISPENSER,
        EntitySpawnReason::Patrol => value::PATROL,
        EntitySpawnReason::TrialSpawner => value::TRIAL_SPAWNER,
        EntitySpawnReason::Load => value::LOAD,
        EntitySpawnReason::DimensionTravel => value::DIMENSION_TRAVEL,
    }
}

unsafe extern "C" fn next_spawn_random(ctx: *mut std::ffi::c_void) -> u64 {
    // SAFETY: the context points to the borrowed RNG closure during the spawn callback.
    unsafe { (*ctx.cast::<&mut dyn FnMut() -> u64>())() }
}

unsafe extern "C" fn on_death_drop(reg: Reg, item: Str, callback: abi::EquipmentDropFn) -> i32 {
    // SAFETY: this ABI call borrows the staging registry and owned item's identifier.
    unsafe { stage(reg, item, Hook::EquipmentDrop(callback)) }
}

unsafe extern "C" fn regional_difficulty(raw: abi::EntityRef) -> f32 {
    // SAFETY: the mob is borrowed for this call.
    let Some(mob) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_mob) else {
        return -1.0;
    };
    let entity = mob.get_entity();
    RegionalDifficulty::at(&entity.world.load(), entity.pos.load()).effective_difficulty
}

fn equipment_drop(
    stack: &ItemStack,
    slot: &EquipmentSlot,
    caused_by_player: bool,
    looting: u32,
    mut random: &mut dyn FnMut() -> u64,
) -> Option<bool> {
    let callback = lock(&HOOKS)
        .as_ref()?
        .equipment_drop
        .get(stack.item.registry_key)
        .copied()?;
    let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
    // SAFETY: the callback borrows the stack bytes and RNG synchronously.
    let decision = unsafe {
        callback(
            Str::new(&bytes),
            slot.get_slot_index(),
            caused_by_player,
            looting,
            abi::SpawnRandom {
                ctx: ptr::from_mut(&mut random).cast(),
                next_u64: next_spawn_random,
            },
        )
    };
    match decision {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn invoke_spawn(
    callback: abi::VanillaSpawnFn,
    world: &World,
    base: &dyn EntityBase,
    reason: EntitySpawnReason,
    mut random: &mut dyn FnMut() -> u64,
) {
    // SAFETY: the callback borrows the world, entity and RNG synchronously.
    unsafe {
        callback(
            ptr::from_ref(world).cast(),
            ptr::from_ref(&base).cast(),
            spawn_reason(reason),
            abi::SpawnRandom {
                ctx: ptr::from_mut(&mut random).cast(),
                next_u64: next_spawn_random,
            },
        );
    }
}

fn dispatch_spawn(
    world: &World,
    base: &dyn EntityBase,
    reason: EntitySpawnReason,
    random: &mut dyn FnMut() -> u64,
) {
    if let Some(kind) = crate::mobs::registered_kind(base) {
        if let Some(callback) = crate::mobs::spawn_context_callback(kind) {
            invoke_spawn(callback, world, base, reason, random);
        }
        return;
    }
    let key = base.get_entity().entity_type.registry_key();
    let callbacks = lock(&HOOKS)
        .as_ref()
        .and_then(|hooks| hooks.vanilla_spawn.get(key).cloned());
    if let Some(callbacks) = callbacks {
        for callback in callbacks {
            crate::mob_ai::with_spawn_mob(base, || {
                invoke_spawn(callback, world, base, reason, random);
            });
        }
    }
}

unsafe extern "C" fn roll_spawn_equipment(
    raw_world: abi::WorldRef,
    raw: abi::EntityRef,
    key: Str,
    sink: abi::Sink,
) -> bool {
    if !(1..=256).contains(&key.len) {
        return false;
    }
    // SAFETY: the world and entity are borrowed for the active callback.
    let (Some(world), Some(base)) = (unsafe { crate::content::world(raw_world) }, unsafe {
        crate::content::entity(raw)
    }) else {
        return false;
    };
    if base.get_mob().is_none() || !ptr::eq(world, base.get_entity().world.load().as_ref()) {
        return false;
    }
    // SAFETY: the mod borrows the table key for this call.
    let Some(table) = world.get_loot_table(unsafe { key.str() }) else {
        return false;
    };
    let params = LootContextParameters {
        world: Some(world),
        position: Some(base.get_entity().pos.load()),
        this_entity: Some(base),
        world_time: world.get_time_of_day() as u64,
        is_raining: Some(world.is_raining()),
        is_thundering: Some(world.is_thundering()),
        ..Default::default()
    };
    let Some(saved) = generate_loot_from_handle(&table, 0, &params)
        .into_iter()
        .find_map(|stack| stack.to_nbt())
    else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    // SAFETY: the bytes are live for the synchronous sink call.
    unsafe { (sink.put)(sink.ctx, 0, Str::new(&bytes)) };
    true
}

fn install_spawn_dispatch(hooks: &mut Hooks, kind: &EntityType) {
    if hooks.spawn_types.insert(kind.id) && !install_mob_spawn_hook(kind, dispatch_spawn) {
        tracing::error!(
            "moddedmc: spawn hook already installed for {}",
            kind.registry_key()
        );
    }
}

pub fn register_spawn_type(kind: &EntityType) {
    install_spawn_dispatch(lock(&HOOKS).get_or_insert_default(), kind);
}

/// Commit a mod's staged hooks after its registration succeeded.
pub fn register(staged: Vec<(String, Hook)>) {
    if staged.is_empty() {
        return;
    }
    let mut hooks = lock(&HOOKS);
    let hooks = hooks.get_or_insert_default();
    for (item, hook) in staged {
        if matches!(hook, Hook::BlockingItem(_) | Hook::BlockingMob(_))
            && hooks.blocking_item.is_empty()
            && hooks.blocking_mob.is_empty()
            && !install_item_blocking_hook(blocking_hit)
        {
            tracing::error!("moddedmc: item blocking hook already installed");
        }
        match hook {
            Hook::PlayerAdmission(callback) => {
                if hooks.player_admission.is_empty()
                    && !install_equipment_admission(player_equipment_admission)
                {
                    tracing::error!("moddedmc: player equipment admission hook already installed");
                }
                hooks.player_admission.insert(item, callback);
            }
            Hook::PowderSnowBootMarker => {
                pumpkin_core::block::blocks::powder_snow::register_boot_marker(item);
            }
            Hook::BlockingItem(callback) => {
                hooks.blocking_item.insert(item, callback);
            }
            Hook::BlockingMob(callback) => {
                hooks.blocking_mob.insert(item, callback);
            }
            Hook::EquipmentDrop(callback) => {
                if hooks.equipment_drop.is_empty() && !install_equipment_drop_hook(equipment_drop) {
                    tracing::error!("moddedmc: equipment drop hook already installed");
                }
                hooks.equipment_drop.insert(item, callback);
            }
            Hook::Worn(callback) => {
                hooks.worn.insert(item, callback);
            }
            Hook::Weapon(callback) => {
                hooks.weapon.insert(item, callback);
            }
            Hook::SuccessfulWeapon(callback) => {
                hooks.successful_weapon.insert(item, callback);
            }
            Hook::SuccessfulWeaponWear(callback) => {
                hooks.successful_weapon_wear.insert(item, callback);
            }
            Hook::Blocking(callback) => {
                hooks.blocking.insert(item, callback);
            }
            Hook::CausingWeapon(callback) => {
                hooks.causing_weapon.insert(item, callback);
            }
            Hook::BlockingDuration(ticks) => {
                pumpkin_data::item_stack::register_blocking_use_duration(item, ticks);
            }
            Hook::Spawn(callback) => {
                if hooks.spawn.is_empty() && !install_spawn_equipment_hook(spawn_equipment) {
                    tracing::error!("moddedmc: spawn equipment hook already installed");
                }
                hooks.spawn.entry(item).or_default().push(callback);
            }
            Hook::VanillaSpawn(callback) => {
                if let Some(kind) = EntityType::from_name(&item) {
                    install_spawn_dispatch(hooks, kind);
                }
                hooks.vanilla_spawn.entry(item).or_default().push(callback);
            }
            Hook::EquipmentConversion(callback) => {
                if hooks.equipment_conversion.is_empty()
                    && !install_equipment_conversion_hook(equipment_conversion)
                {
                    tracing::error!("moddedmc: equipment conversion hook already installed");
                }
                hooks.equipment_conversion.insert(item, callback);
            }
            Hook::EquipmentDropChance(callback) => {
                if hooks.equipment_drop_chance.is_empty()
                    && !install_equipment_drop_policy(equipment_drop_chance)
                {
                    tracing::error!("moddedmc: equipment drop policy already installed");
                }
                hooks.equipment_drop_chance.insert(item, callback);
            }
            Hook::EquipmentDropActorChance(callback) => {
                // Only stage_item_hook can admit this variant for a registered item.
                // Do not silently accept a hook that has no native dispatch.
                assert_eq!(EQUIPMENT_DROP_ACTOR_POLICY_READY.get(), Some(&true));
                assert!(!hooks.equipment_drop_chance.contains_key(&item));
                hooks.equipment_drop_actor_chance.insert(item, callback);
            }
        }
    }
}

fn equipment_conversion(world: &World, source: &dyn EntityBase, target: &dyn EntityBase) {
    let Some(living) = target.get_living_entity() else {
        return;
    };
    let callbacks = {
        let hooks = lock(&HOOKS);
        let Some(hooks) = hooks.as_ref() else { return };
        lock(&living.entity_equipment)
            .equipment
            .values()
            .filter_map(|stack| {
                let callback = hooks
                    .equipment_conversion
                    .get(stack.item.registry_key)
                    .copied()?;
                let nbt = stack.to_nbt()?;
                Some((callback, Nbt::from(nbt).write_canonical()))
            })
            .collect::<Vec<_>>()
    };
    for (callback, stack) in callbacks {
        // SAFETY: the conversion lends both entities and a complete saved stack for this call.
        unsafe {
            callback(
                ptr::from_ref(world).cast(),
                ptr::from_ref(&source).cast(),
                ptr::from_ref(&target).cast(),
                Str::new(&stack),
            );
        }
    }
}

fn equipment_drop_chance(stack: &ItemStack, player_kill: bool, looting: u32) -> Option<f32> {
    let callback = lock(&HOOKS)
        .as_ref()?
        .equipment_drop_chance
        .get(stack.item.registry_key)
        .copied()?;
    let saved = Nbt::from(stack.to_nbt()?).write_canonical();
    // SAFETY: the saved stack is borrowed until the pure chance callback returns.
    let chance = unsafe { callback(Str::new(&saved), player_kill, looting) };
    (0.0..=1.0).contains(&chance).then_some(chance)
}

fn equipment_drop_actor_code(actor: EquipmentDropActorKind) -> u32 {
    match actor {
        EquipmentDropActorKind::NonPlayer => abi::equipment_drop_actor::NON_PLAYER,
        EquipmentDropActorKind::ClientBackedPlayer => {
            abi::equipment_drop_actor::CLIENT_BACKED_PLAYER
        }
        EquipmentDropActorKind::SimulatedPlayer => abi::equipment_drop_actor::SIMULATED_PLAYER,
    }
}

fn equipment_drop_actor_chance(
    stack: &ItemStack,
    actor: EquipmentDropActorKind,
    looting: u32,
) -> Option<f32> {
    let callback = lock(&HOOKS)
        .as_ref()?
        .equipment_drop_actor_chance
        .get(stack.item.registry_key)
        .copied()?;
    let saved = Nbt::from(stack.to_nbt()?).write_canonical();
    // SAFETY: the saved stack is borrowed until the pure chance callback returns.
    let chance = unsafe { callback(Str::new(&saved), equipment_drop_actor_code(actor), looting) };
    (0.0..=1.0).contains(&chance).then_some(chance)
}

fn blocking_hit(hit: &ItemBlockingHit<'_>) -> ItemBlockingResult {
    let kind = crate::mobs::registered_kind(hit.defender);
    let callback = lock(&HOOKS).as_ref().and_then(|hooks| {
        kind.and_then(|kind| hooks.blocking_mob.get(kind))
            .copied()
            .map(BlockingItemHook::Legacy)
            .or_else(|| hooks.blocking_item.get(hit.item.registry_key).copied())
    });
    let default = ItemBlockingResult {
        blocked: hit.blocked,
        wear: hit.wear,
        secondary: None,
    };
    let Some(callback) = callback else {
        return default;
    };
    let id = hit
        .defender
        .get_entity()
        .world
        .load()
        .server
        .upgrade()
        .map_or_else(
            || pumpkin_data::data_component_impl::IDSetContent::to_string(hit.damage_type),
            |server| crate::mob_ai::damage_type_name(&server, hit.damage_type),
        );
    let native = abi::BlockingHit {
        defender: ptr::from_ref(&hit.defender).cast(),
        attacker: hit
            .attacker
            .as_ref()
            .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast()),
        direct: hit
            .direct
            .as_ref()
            .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast()),
        item: Str::from(hit.item.registry_key),
        damage_type: Str::from(id.as_str()),
        incoming: hit.incoming,
        blocked: hit.blocked,
        wear: hit.wear,
        disable_ticks: hit.disable_ticks,
        main_hand: hit.hand == Hand::Right,
    };
    let mut result = abi::BlockingResolutionWithDamage {
        block: abi::BlockingResolution {
            blocked: hit.blocked,
            wear: hit.wear,
        },
        secondary_type: Str::new(&[]),
        secondary_amount: 0.0,
    };
    // SAFETY: native context strings, handles and output are borrowed until the callback returns.
    unsafe {
        match callback {
            BlockingItemHook::Legacy(callback) => {
                callback(&raw const native, &raw mut result.block);
            }
            BlockingItemHook::WithDamage(callback) => callback(&raw const native, &raw mut result),
        }
    }
    let secondary = (result.secondary_amount.is_finite()
        && result.secondary_amount > 0.0
        && result.secondary_amount <= hit.incoming
        && (1..=256).contains(&result.secondary_type.len)
        && !result.secondary_type.ptr.is_null())
    .then(|| {
        // SAFETY: the extended ABI requires static storage for a nonempty damage key.
        let key = std::str::from_utf8(unsafe { result.secondary_type.bytes() }).ok()?;
        let world = hit.defender.get_entity().world.load();
        let server = world.server.upgrade()?;
        let damage = server.datapack_manager.get_damage_type(key).or_else(|| {
            pumpkin_data::damage::DamageType::from_name(
                key.strip_prefix("minecraft:").unwrap_or(key),
            )
        })?;
        Some((damage, result.secondary_amount))
    })
    .flatten();
    ItemBlockingResult {
        blocked: result.block.blocked,
        wear: result.block.wear,
        secondary,
    }
}

/// The damage `attacker` deals with a content weapon that registered a hit hook.
pub fn weapon_hit(item: &str, attacker: &Player, target: &dyn EntityBase, damage: f32) -> f32 {
    let Some(callback) = lock(&HOOKS)
        .as_ref()
        .and_then(|hooks| hooks.weapon.get(item).copied())
    else {
        return damage;
    };
    let world = attacker.living_entity.entity.world.load_full();
    let attacker: &dyn EntityBase = attacker;
    let damage_type = "minecraft:player_attack";
    // SAFETY: the world, both entities and the ids outlive this synchronous callback.
    let adjusted = unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            Str::new(item.as_bytes()),
            ptr::from_ref(&attacker).cast(),
            ptr::from_ref(&target).cast(),
            Str::new(damage_type.as_bytes()),
            damage,
        )
    };
    if adjusted.is_finite() && adjusted >= 0.0 {
        adjusted
    } else {
        damage
    }
}

pub fn successful_weapon_hit(item: &str, attacker: &Player, target: &dyn EntityBase, damage: f32) {
    let Some(callback) = lock(&HOOKS)
        .as_ref()
        .and_then(|hooks| hooks.successful_weapon.get(item).copied())
    else {
        return;
    };
    let world = attacker.living_entity.entity.world.load_full();
    let attacker: &dyn EntityBase = attacker;
    // SAFETY: world, entities and item live through this synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            Str::new(item.as_bytes()),
            ptr::from_ref(&attacker).cast(),
            ptr::from_ref(&target).cast(),
            damage,
        );
    }
}

pub fn observes_successful_weapon_wear(item: &str) -> bool {
    lock(&HOOKS)
        .as_ref()
        .is_some_and(|hooks| hooks.successful_weapon_wear.contains_key(item))
}

pub fn successful_weapon_wear(
    item: &str,
    attacker: &Player,
    target: &dyn EntityBase,
    damage: f32,
    outcome: &pumpkin_core::item::MeleeWearOutcome,
    accepted_world: &Arc<World>,
) {
    use pumpkin_core::item::MeleeWearOutcome;

    let Some(callback) = lock(&HOOKS)
        .as_ref()
        .and_then(|hooks| hooks.successful_weapon_wear.get(item).copied())
    else {
        return;
    };
    if !Arc::ptr_eq(accepted_world, &attacker.world())
        || !Arc::ptr_eq(accepted_world, &target.get_entity().world.load_full())
        || attacker.living_entity.entity.is_removed()
        || target.get_entity().is_removed()
    {
        return;
    }
    let saved = match outcome {
        MeleeWearOutcome::Surviving(stack) => stack
            .to_nbt()
            .map(|tag| Nbt::from(tag).write_canonical())
            .filter(|bytes| (1..=abi::MAX_STACK_BYTES).contains(&bytes.len())),
        MeleeWearOutcome::Broken
        | MeleeWearOutcome::Unavailable
        | MeleeWearOutcome::LegacyRegion => None,
    };
    let outcome = match outcome {
        MeleeWearOutcome::Surviving(_) if saved.is_some() => abi::MELEE_WEAR_SURVIVING,
        MeleeWearOutcome::Broken => abi::MELEE_WEAR_BROKEN,
        MeleeWearOutcome::LegacyRegion => abi::MELEE_WEAR_LEGACY_REGION,
        _ => abi::MELEE_WEAR_UNAVAILABLE,
    };
    let bytes = saved
        .as_ref()
        .map_or(Str::EMPTY, |value| Str::new(value.as_ref()));
    let attacker: &dyn EntityBase = attacker;
    // SAFETY: world, actual entities, item id and the native committed snapshot
    // are borrowed for this synchronous observation, not retained by the host.
    unsafe {
        callback(
            ptr::from_ref(accepted_world.as_ref()).cast(),
            Str::new(item.as_bytes()),
            ptr::from_ref(&attacker).cast(),
            ptr::from_ref(&target).cast(),
            damage,
            outcome,
            bytes,
        );
    }
}

const ARMOR: [EquipmentSlot; 4] = [
    EquipmentSlot::HEAD,
    EquipmentSlot::CHEST,
    EquipmentSlot::LEGS,
    EquipmentSlot::FEET,
];

fn armor_ids(living: &LivingEntity) -> [String; 4] {
    let equipment = lock(&living.entity_equipment);
    ARMOR.map(|slot| {
        let key = equipment
            .equipment
            .get(&slot)
            .filter(|stack| !stack.is_empty())
            .map_or("air", |stack| stack.item.registry_key);
        if key.contains(':') {
            key.to_owned()
        } else {
            format!("minecraft:{key}")
        }
    })
}

const EMPTY_ARMOR_IDS: &[u8] = b"minecraft:air\nminecraft:air\nminecraft:air\nminecraft:air";

unsafe fn emit_armor_ids(living: &LivingEntity, out: &abi::Sink) {
    const PREFIX: &[u8] = b"minecraft:";
    let keys: [&'static str; 4] = {
        let equipment = lock(&living.entity_equipment);
        if equipment.equipment.is_empty() {
            drop(equipment);
            // SAFETY: static slice lives beyond the synchronous sink call.
            unsafe { (out.put)(out.ctx, 0, Str::new(EMPTY_ARMOR_IDS)) };
            return;
        }
        let mut keys = ["air"; 4];
        let mut any_armor = false;
        for (idx, slot) in ARMOR.iter().enumerate() {
            if let Some(stack) = equipment.equipment.get(slot).filter(|s| !s.is_empty()) {
                keys[idx] = stack.item.registry_key;
                any_armor = true;
            }
        }
        if !any_armor {
            drop(equipment);
            // SAFETY: static slice lives beyond the synchronous sink call.
            unsafe { (out.put)(out.ctx, 0, Str::new(EMPTY_ARMOR_IDS)) };
            return;
        }
        keys
    };
    let mut stack_buf = [0u8; 256];
    let mut len = 0usize;
    let mut overflow = false;
    for (idx, key) in keys.iter().enumerate() {
        let kb = key.as_bytes();
        let need_prefix = !kb.contains(&b':');
        let add = usize::from(idx > 0) + if need_prefix { PREFIX.len() } else { 0 } + kb.len();
        if len + add > stack_buf.len() {
            overflow = true;
            break;
        }
        if idx > 0 {
            stack_buf[len] = b'\n';
            len += 1;
        }
        if need_prefix {
            stack_buf[len..len + PREFIX.len()].copy_from_slice(PREFIX);
            len += PREFIX.len();
        }
        stack_buf[len..len + kb.len()].copy_from_slice(kb);
        len += kb.len();
    }
    if !overflow {
        // SAFETY: `stack_buf` lives until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(&stack_buf[..len])) };
        return;
    }
    let mut ids = String::with_capacity(256);
    for (idx, key) in keys.iter().enumerate() {
        if idx > 0 {
            ids.push('\n');
        }
        if !key.contains(':') {
            ids.push_str("minecraft:");
        }
        ids.push_str(key);
    }
    // SAFETY: the IDs live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(ids.as_bytes())) };
}

unsafe extern "C" fn worn_armor(raw: abi::EntityRef, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    // SAFETY: `out` is a valid synchronous sink.
    unsafe { emit_armor_ids(&player.living_entity, &out) };
    true
}

unsafe extern "C" fn living_armor(raw: abi::EntityRef, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(living) =
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_living_entity)
    else {
        return false;
    };
    // SAFETY: `out` is a valid synchronous sink.
    unsafe { emit_armor_ids(living, &out) };
    true
}

fn held_stack(base: &dyn EntityBase, main_hand: bool) -> Option<ItemStack> {
    let living = base.get_living_entity()?;
    let stack = if main_hand {
        living.held_item(base)
    } else {
        living.off_hand_item(base)
    };
    (!stack.is_empty()).then_some(stack)
}

unsafe extern "C" fn living_held_item(
    raw: abi::EntityRef,
    main_hand: bool,
    out: abi::Sink,
) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(base) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let key: &'static str = if let Some(player) = base.get_player() {
        let inv = player.inventory();
        if main_hand {
            let selected = inv.get_selected_slot() as usize;
            let guard = inv
                .main_inventory
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(stack) = guard.get(selected).filter(|s| !s.is_empty()) else {
                return false;
            };
            stack.item.registry_key
        } else {
            let Some(equip_slot) = inv
                .equipment_slots
                .get(&pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT)
            else {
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
        }
    } else {
        let Some(living) = base.get_living_entity() else {
            return false;
        };
        let slot = if main_hand {
            EquipmentSlot::MAIN_HAND
        } else {
            EquipmentSlot::OFF_HAND
        };
        let equipment = lock(&living.entity_equipment);
        let Some(stack) = equipment.equipment.get(&slot).filter(|s| !s.is_empty()) else {
            return false;
        };
        stack.item.registry_key
    };
    // SAFETY: `out` is a valid synchronous sink.
    unsafe { crate::entities::emit_namespaced_key(key, &out) };
    true
}

unsafe extern "C" fn living_held_stack(
    raw: abi::EntityRef,
    main_hand: bool,
    out: abi::Sink,
) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(saved) = (unsafe { crate::content::entity(raw) })
        .and_then(|base| held_stack(base, main_hand))
        .and_then(|stack| stack.to_nbt())
    else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    // SAFETY: the bytes live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

fn non_player_living(base: &dyn EntityBase) -> Option<&LivingEntity> {
    if base.get_player().is_some() || !base.get_entity().is_alive() {
        return None;
    }
    base.get_living_entity()
}

fn active_hand(living: &LivingEntity) -> Option<Hand> {
    *lock(&living.active_hand)
}

unsafe extern "C" fn living_slot_stack(raw: abi::EntityRef, slot: i32, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed for the current synchronous world callback.
    let (Some(base), Some(slot)) = (
        unsafe { crate::content::entity(raw) },
        EquipmentSlot::from_slot_index(slot),
    ) else {
        return false;
    };
    let stack = if let Some(player) = base.get_player() {
        let Some(index) = player.inventory.equipment_slot_index(slot) else {
            return false;
        };
        player.inventory.get_slot(index)
    } else if let Some(living) = base.get_living_entity() {
        lock(&living.entity_equipment).get(slot)
    } else {
        return false;
    };
    let Some(saved) = stack.to_nbt() else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: bounded canonical bytes live until the sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn wear_armor_slot(
    raw: abi::EntityRef,
    slot: i32,
    expected: Str,
    amount: u32,
) -> bool {
    if !(1..=1024).contains(&amount)
        || !(1..=abi::MAX_STACK_BYTES).contains(&expected.len)
        || expected.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the living entity and bounded canonical preimage are borrowed for this callback.
    let (Some(base), Some(slot)) = (
        unsafe { crate::content::entity(raw) },
        EquipmentSlot::from_slot_index(slot),
    ) else {
        return false;
    };
    // SAFETY: the caller lends the checked nonempty bytes for this synchronous roll.
    pumpkin_core::entity::living::damage_equipped_armor_exact(
        base,
        slot,
        unsafe { expected.bytes() },
        amount as i32,
    )
}

unsafe extern "C" fn set_living_equipment(
    raw: abi::EntityRef,
    slot: i32,
    stack: Str,
    suppress_drop: bool,
) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(base) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let (Some(living), Some(slot)) = (
        non_player_living(base),
        EquipmentSlot::from_slot_index(slot),
    ) else {
        return false;
    };
    let stack = if stack.len == 0 {
        ItemStack::EMPTY.clone()
    } else {
        let Some(stack) = crate::stacks::read_stack(stack)
            .filter(|stack| !stack.is_empty() && stack.item_count <= stack.get_max_stack_size())
        else {
            return false;
        };
        stack
    };
    let _mutation = base.get_entity().checkpoint_mutation();
    apply_living_equipment(living, slot, stack, suppress_drop);
    true
}

/// The caller holds the entity's mutation or checkpoint guard.
pub fn apply_living_equipment(
    living: &LivingEntity,
    slot: &EquipmentSlot,
    stack: ItemStack,
    suppress_drop: bool,
) {
    let selected = match active_hand(living) {
        Some(Hand::Right) => *slot == EquipmentSlot::MAIN_HAND,
        Some(Hand::Left) => *slot == EquipmentSlot::OFF_HAND,
        None => false,
    };
    if selected {
        let mut active = lock(&living.item_in_use);
        if stack.is_empty()
            || active
                .as_ref()
                .is_some_and(|item| item.item.id != stack.item.id)
        {
            drop(active);
            living.clear_active_hand();
        } else {
            *active = Some(stack.clone());
        }
    }
    if suppress_drop {
        lock(&living.equipment_drop_chances).insert(slot.clone(), 0.0);
    }
    let previous = lock(&living.entity_equipment).put(slot, stack.clone());
    if previous.item_count != stack.item_count || !previous.are_items_and_components_equal(&stack) {
        living.send_equipment_changes(&[(slot.clone(), stack)]);
    }
}

unsafe extern "C" fn start_living_use(raw: abi::EntityRef, main_hand: bool, ticks: i32) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(base) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let (Some(living), Some(stack)) = (non_player_living(base), held_stack(base, main_hand)) else {
        return false;
    };
    let hand = if main_hand { Hand::Right } else { Hand::Left };
    let native_ticks = match stack.item.id {
        id if id == Item::BOW.id => pumpkin_core::item::items::bow::BowItem::USE_DURATION,
        id if id == Item::CROSSBOW.id => i32::MAX,
        _ => stack.get_max_use_time(),
    };
    // Shield delay is measured against the item's native duration.
    let duration = if ticks == 0
        || stack
            .get_data_component::<pumpkin_data::data_component_impl::BlocksAttacksImpl>()
            .is_some()
    {
        native_ticks
    } else {
        ticks
    };
    if ticks < 0 || duration <= 0 {
        return false;
    }
    if let Some(active) = active_hand(living) {
        return active == hand;
    }
    living.set_active_hand(hand, stack, duration);
    true
}

unsafe extern "C" fn stop_living_use(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(living) = (unsafe { crate::content::entity(raw) }).and_then(non_player_living) else {
        return false;
    };
    if active_hand(living).is_some() {
        living.clear_active_hand();
    }
    true
}

unsafe extern "C" fn swing_living_arm(raw: abi::EntityRef, main_hand: bool) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(living) = (unsafe { crate::content::entity(raw) }).and_then(non_player_living) else {
        return false;
    };
    if main_hand {
        living.swing_hand();
    } else {
        living.swing_off_hand();
    }
    true
}

unsafe extern "C" fn living_use_state(raw: abi::EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(living) =
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_living_entity)
    else {
        return -1;
    };
    use_state(living)
}

fn use_state(living: &LivingEntity) -> i32 {
    active_hand(living).map_or(0, |hand| {
        (if hand == Hand::Right { 1 } else { 2 }) | (i32::from(living.is_blocking()) << 2)
    })
}

/// Observe damage caused by a living entity's currently held weapon.
pub struct CausingWeaponHurtHandler;

impl EventRwHandler<EntityDamageEvent> for CausingWeaponHurtHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled()
                || lock(&HOOKS)
                    .as_ref()
                    .is_none_or(|hooks| hooks.causing_weapon.is_empty())
            {
                return;
            }
            let Some(cause) = event.causing_entity_id else {
                return;
            };
            let Some((world, target, attacker)) = server.worlds.load().iter().find_map(|world| {
                Some((
                    world.clone(),
                    world.get_entity_by_id(event.entity_id)?,
                    world.get_entity_by_id(cause)?,
                ))
            }) else {
                return;
            };
            if target.get_living_entity().is_none() || attacker.get_living_entity().is_none() {
                return;
            }
            let Some(stack) = held_stack(attacker.as_ref(), true) else {
                return;
            };
            let item = stack.item.registry_key;
            let Some(callback) = lock(&HOOKS)
                .as_ref()
                .and_then(|hooks| hooks.causing_weapon.get(item).copied())
            else {
                return;
            };
            let name = crate::mob_ai::damage_type_name(server, &event.damage_type);
            let attacker: &dyn EntityBase = attacker.as_ref();
            let target: &dyn EntityBase = target.as_ref();
            let adjusted = crate::mob_ai::with_damage_source(event, || {
                // SAFETY: borrowed world, entity handles and ids live through callback.
                unsafe {
                    callback(
                        ptr::from_ref(world.as_ref()).cast(),
                        Str::new(item.as_bytes()),
                        ptr::from_ref(&attacker).cast(),
                        ptr::from_ref(&target).cast(),
                        Str::new(name.as_bytes()),
                        event.damage,
                    )
                }
            });
            if adjusted.is_finite() && adjusted >= 0.0 {
                event.damage = adjusted;
            }
        })
    }
}

/// Dispatch a content item's reaction to incoming damage during active blocking,
/// before vanilla directional checks, wear and damage reduction.
pub struct BlockingHurtHandler;

impl EventRwHandler<EntityDamageEvent> for BlockingHurtHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled()
                || lock(&HOOKS)
                    .as_ref()
                    .is_none_or(|hooks| hooks.blocking.is_empty())
            {
                return;
            }
            let Some((world, entity)) = server.worlds.load().iter().find_map(|world| {
                world
                    .get_entity_by_id(event.entity_id)
                    .map(|entity| (world.clone(), entity))
            }) else {
                return;
            };
            let Some(living) = entity
                .get_living_entity()
                .filter(|living| living.is_blocking())
            else {
                return;
            };
            let Some(hand) = active_hand(living) else {
                return;
            };
            let Some(stack) = held_stack(entity.as_ref(), hand == Hand::Right) else {
                return;
            };
            let item = stack.item.registry_key;
            let Some(callback) = lock(&HOOKS)
                .as_ref()
                .and_then(|hooks| hooks.blocking.get(item).copied())
            else {
                return;
            };
            let attacker = event
                .causing_entity_id
                .and_then(|id| world.get_entity_by_id(id));
            let cause = attacker.as_deref();
            let base: &dyn EntityBase = entity.as_ref();
            let name = crate::mob_ai::damage_type_name(server, &event.damage_type);
            let wear = crate::mob_ai::with_damage_source(event, || {
                // SAFETY: world, entity handles and strings are borrowed for the synchronous callback.
                unsafe {
                    callback(
                        ptr::from_ref(world.as_ref()).cast(),
                        Str::new(item.as_bytes()),
                        ptr::from_ref(&base).cast(),
                        cause
                            .as_ref()
                            .map_or(ptr::null(), |cause| ptr::from_ref(cause).cast()),
                        event.causing_entity_id == event.direct_entity_id,
                        Str::new(name.as_bytes()),
                        event.damage,
                    )
                }
            });
            if wear > 0
                && active_hand(living) == Some(hand)
                && held_stack(base, hand == Hand::Right)
                    .is_some_and(|held| held.item.id == stack.item.id)
            {
                let slot = if hand == Hand::Right {
                    EquipmentSlot::MAIN_HAND
                } else {
                    EquipmentSlot::OFF_HAND
                };
                if living.damage_equipped_item(&world, &slot, wear) {
                    // The directional check compares the active stack including
                    // damage. A durability change must not cancel this same hit.
                    match held_stack(base, hand == Hand::Right) {
                        Some(updated) if updated.item.id == stack.item.id => {
                            *lock(&living.item_in_use) = Some(updated);
                        }
                        _ => living.clear_active_hand(),
                    }
                }
            }
        })
    }
}

unsafe extern "C" fn living_use_details(
    raw: abi::EntityRef,
    out: *mut abi::LivingUseDetails,
) -> bool {
    // SAFETY: the entity and writable output are borrowed for this call.
    let (Some(base), Some(out)) = (unsafe { (crate::content::entity(raw), out.as_mut()) }) else {
        return false;
    };
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    let left_dominant = base.get_player().map_or_else(
        || {
            base.get_mob()
                .is_some_and(|mob| mob.get_mob_entity().is_left_handed())
        },
        |player| player.config.load().main_hand == Hand::Left,
    );
    let state = use_state(living);
    let (elapsed, remaining) = if state == 0 {
        (0, 0)
    } else {
        let remaining = living
            .item_use_time
            .load(std::sync::atomic::Ordering::Relaxed);
        let duration = living
            .item_use_duration
            .load(std::sync::atomic::Ordering::Relaxed);
        (duration.saturating_sub(remaining).max(0), remaining.max(0))
    };
    *out = abi::LivingUseDetails {
        state,
        elapsed,
        remaining,
        left_dominant,
    };
    true
}

/// Lets each distinct worn content item with a hurt hook change or cancel a player's damage.
pub struct WornHurtHandler;

impl EventRwHandler<EntityDamageEvent> for WornHurtHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityDamageEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled() {
                return;
            }
            let (player, armor, worn) = {
                let hooks = lock(&HOOKS);
                let Some(hooks) = hooks.as_ref().filter(|hooks| !hooks.worn.is_empty()) else {
                    return;
                };
                let Some(player) = server
                    .worlds
                    .load()
                    .iter()
                    .find_map(|world| world.get_player_by_id(event.entity_id))
                else {
                    return;
                };
                let armor = armor_ids(&player.living_entity);
                let mut worn: Vec<(String, abi::WornHurtFn)> = Vec::new();
                for key in &armor {
                    if let Some(&callback) = hooks.worn.get(key)
                        && !worn.iter().any(|(id, _)| id == key)
                    {
                        worn.push((key.clone(), callback));
                    }
                }
                (player, armor, worn)
            };
            if worn.is_empty() {
                return;
            }
            let ids = [0, 1, 2, 3].map(|slot| Str::new(armor[slot].as_bytes()));
            // `registry_key` is the death message id (`inFire`); this is `minecraft:in_fire`.
            let name = crate::mob_ai::damage_type_name(server, &event.damage_type);
            let world = player.living_entity.entity.world.load_full();
            let fall = player.living_entity.entity.fall_distance.load() as f32;
            let base: &dyn EntityBase = player.as_ref();
            for (item, callback) in worn {
                // SAFETY: the world, player and ids outlive this synchronous callback.
                let amount = crate::mob_ai::with_damage_source(event, || unsafe {
                    callback(
                        ptr::from_ref(world.as_ref()).cast(),
                        Str::new(item.as_bytes()),
                        ptr::from_ref(&base).cast(),
                        &raw const ids,
                        Str::new(name.as_bytes()),
                        event.damage,
                        fall,
                    )
                });
                if amount < 0.0 {
                    event.set_cancelled(true);
                    return;
                }
                if amount.is_finite() {
                    event.damage = amount;
                }
            }
        })
    }
}

#[cfg(test)]
mod equipment_drop_actor_tests {
    use super::*;
    use std::cell::Cell;

    unsafe extern "C" fn old_chance(_: Str, _: bool, _: u32) -> f32 {
        f32::NAN
    }

    unsafe extern "C" fn actor_chance(_: Str, _: u32, _: u32) -> f32 {
        f32::NAN
    }

    #[test]
    fn native_actor_policy_readiness_is_confirmed_once_or_stays_refused() {
        for installed in [false, true] {
            let state = OnceLock::new();
            let calls = Cell::new(0);
            assert_eq!(
                install_actor_policy_once(&state, || {
                    calls.set(calls.get() + 1);
                    installed
                }),
                installed
            );
            assert_eq!(
                install_actor_policy_once(&state, || panic!("native policy installed twice")),
                installed
            );
            assert_eq!(calls.get(), 1);
        }
    }

    #[test]
    fn actor_chance_stage_requires_ownership_and_native_readiness() {
        let old = Hook::EquipmentDropChance(old_chance);
        let new = Hook::EquipmentDropActorChance(actor_chance);
        let mut staged = Vec::new();
        assert_eq!(
            stage_item_hook(&mut staged, false, "demo:bag", new, || {
                panic!("unowned hook tried native installation")
            }),
            code::INVALID_DEFINITION
        );
        assert_eq!(
            stage_item_hook(&mut staged, true, "demo:bag", new, || false),
            code::INVALID_DEFINITION
        );
        assert!(staged.is_empty());
        assert_eq!(
            stage_item_hook(&mut staged, true, "demo:bag", new, || true),
            code::OK
        );
        for duplicate in [old, new] {
            assert_eq!(
                stage_item_hook(&mut staged, true, "demo:bag", duplicate, || {
                    panic!("duplicate hook tried native installation")
                }),
                code::DUPLICATE_ID
            );
        }
        assert_eq!(staged.len(), 1);
        assert_eq!(
            stage_item_hook(&mut staged, true, "demo:other", old, || {
                panic!("legacy chance depends on new native hook")
            }),
            code::OK
        );
        assert_eq!(
            stage_item_hook(&mut staged, true, "demo:other", new, || {
                panic!("duplicate legacy chance tried native installation")
            }),
            code::DUPLICATE_ID
        );
        assert_eq!(staged.len(), 2);
    }

    #[test]
    fn native_actor_codes_are_explicit() {
        assert_eq!(
            equipment_drop_actor_code(EquipmentDropActorKind::NonPlayer),
            abi::equipment_drop_actor::NON_PLAYER
        );
        assert_eq!(
            equipment_drop_actor_code(EquipmentDropActorKind::ClientBackedPlayer),
            abi::equipment_drop_actor::CLIENT_BACKED_PLAYER
        );
        assert_eq!(
            equipment_drop_actor_code(EquipmentDropActorKind::SimulatedPlayer),
            abi::equipment_drop_actor::SIMULATED_PLAYER
        );
    }
}

#[cfg(test)]
mod successful_weapon_wear_tests {
    use super::*;

    unsafe extern "C" fn legacy(
        _: abi::WorldRef,
        _: Str,
        _: abi::EntityRef,
        _: abi::EntityRef,
        _: f32,
    ) {
    }

    unsafe extern "C" fn post(
        _: abi::WorldRef,
        _: Str,
        _: abi::EntityRef,
        _: abi::EntityRef,
        _: f32,
        _: u8,
        _: Str,
    ) {
    }

    #[test]
    fn same_owned_weapon_cannot_register_both_success_phases() {
        let old = Hook::SuccessfulWeapon(legacy);
        let new = Hook::SuccessfulWeaponWear(post);
        assert!(duplicate_item_hook("demo:club", old, "demo:club", new));
        assert!(duplicate_item_hook("demo:club", new, "demo:club", old));
        assert!(duplicate_item_hook("demo:club", new, "demo:club", new));
        assert!(!duplicate_item_hook("demo:club", old, "demo:spear", new));
    }
}
