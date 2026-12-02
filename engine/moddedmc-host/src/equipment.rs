//! `moddedmc:equipment`: hooks for content items a player wears or holds.
use std::{
    collections::HashMap,
    ptr,
    sync::{Arc, Mutex},
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::{
    entity::{EntityBase, living::LivingEntity, player::Player},
    plugin::{
        BoxFuture, Cancellable, EventRwHandler,
        api::events::entity::entity_damage::EntityDamageEvent,
    },
    server::Server,
};
use pumpkin_data::data_component_impl::EquipmentSlot;

use crate::{lock, native};

pub static EQUIPMENT: abi::EquipmentV1 = abi::EquipmentV1 {
    size: size_of::<abi::EquipmentV1>(),
    on_worn_hurt,
    on_weapon_hit,
    worn_armor,
    on_successful_weapon_hit,
    living_armor,
    stack_slot,
    stack_prevents_armor_change,
    on_living_worn_hurt,
    set_visual_equipment,
};

unsafe extern "C" fn set_visual_equipment(raw: abi::EntityRef, slot: i32, stack: Str) -> bool {
    // SAFETY: the callback borrows the entity.
    let Some(base) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    if base.get_mob().is_none() || crate::mobs::registered_kind(base).is_none() {
        return false;
    }
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    let slot = match slot {
        0 => EquipmentSlot::MAIN_HAND,
        1 => EquipmentSlot::FEET,
        2 => EquipmentSlot::LEGS,
        3 => EquipmentSlot::CHEST,
        4 => EquipmentSlot::HEAD,
        5 => EquipmentSlot::OFF_HAND,
        6 => EquipmentSlot::BODY,
        7 => EquipmentSlot::SADDLE,
        _ => return false,
    };
    let stack = if stack.len == 0 {
        None
    } else {
        let Some(stack) = crate::stacks::read_stack(stack) else {
            return false;
        };
        Some(stack)
    };
    living.set_visual_equipment(slot, stack);
    true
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
pub enum Hook {
    Worn(abi::WornHurtFn),
    LivingWorn(abi::WornHurtFn),
    Weapon(abi::WeaponHitFn),
    SuccessfulWeapon(abi::SuccessfulWeaponHitFn),
}

#[derive(Default)]
struct Hooks {
    worn: HashMap<String, (abi::WornHurtFn, bool)>,
    weapon: HashMap<String, abi::WeaponHitFn>,
    successful_weapon: HashMap<String, abi::SuccessfulWeaponHitFn>,
}

static HOOKS: Mutex<Option<Hooks>> = Mutex::new(None);

/// Stage `hook` for one of the registering mod's own content items.
unsafe fn stage(reg: Reg, item: Str, hook: Hook) -> i32 {
    // SAFETY: the host owns staging and the item id is borrowed for this call.
    let (staging, item) = unsafe { (native::staging(reg), item.str()) };
    if !staging.content_items.iter().any(|entry| entry.id == item) {
        return code::INVALID_DEFINITION;
    }
    let duplicate = staging.equipment.iter().any(|(id, staged)| {
        id == item
            && matches!(
                (staged, hook),
                (
                    Hook::Worn(_) | Hook::LivingWorn(_),
                    Hook::Worn(_) | Hook::LivingWorn(_)
                ) | (Hook::Weapon(_), Hook::Weapon(_))
                    | (Hook::SuccessfulWeapon(_), Hook::SuccessfulWeapon(_))
            )
    });
    if duplicate {
        return code::DUPLICATE_ID;
    }
    staging.equipment.push((item.to_owned(), hook));
    code::OK
}

unsafe extern "C" fn on_worn_hurt(reg: Reg, item: Str, callback: abi::WornHurtFn) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::Worn(callback)) }
}

unsafe extern "C" fn on_living_worn_hurt(reg: Reg, item: Str, callback: abi::WornHurtFn) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::LivingWorn(callback)) }
}

unsafe extern "C" fn on_weapon_hit(reg: Reg, item: Str, callback: abi::WeaponHitFn) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::Weapon(callback)) }
}

unsafe extern "C" fn on_successful_weapon_hit(
    reg: Reg,
    item: Str,
    callback: abi::SuccessfulWeaponHitFn,
) -> i32 {
    // SAFETY: forwarded from the caller.
    unsafe { stage(reg, item, Hook::SuccessfulWeapon(callback)) }
}

/// Commit a mod's staged hooks after its registration succeeded.
pub fn register(staged: Vec<(String, Hook)>) {
    if staged.is_empty() {
        return;
    }
    let mut hooks = lock(&HOOKS);
    let hooks = hooks.get_or_insert_default();
    for (item, hook) in staged {
        match hook {
            Hook::Worn(callback) => hooks.worn.insert(item, (callback, false)).is_some(),
            Hook::LivingWorn(callback) => hooks.worn.insert(item, (callback, true)).is_some(),
            Hook::Weapon(callback) => hooks.weapon.insert(item, callback).is_some(),
            Hook::SuccessfulWeapon(callback) => {
                hooks.successful_weapon.insert(item, callback).is_some()
            }
        };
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

const ARMOR: [EquipmentSlot; 4] = [
    EquipmentSlot::HEAD,
    EquipmentSlot::CHEST,
    EquipmentSlot::LEGS,
    EquipmentSlot::FEET,
];

fn armor_ids(living: &LivingEntity) -> [String; 4] {
    let equipment = lock(&living.entity_equipment);
    ARMOR.map(|slot| {
        let stack = equipment.get(&slot);
        let key = if stack.is_empty() {
            "air"
        } else {
            stack.item.registry_key
        };
        if key.contains(':') {
            key.to_owned()
        } else {
            format!("minecraft:{key}")
        }
    })
}

unsafe extern "C" fn worn_armor(raw: abi::EntityRef, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    let ids = armor_ids(&player.living_entity).join("\n");
    // SAFETY: the IDs live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(ids.as_bytes())) };
    true
}

unsafe extern "C" fn living_armor(raw: abi::EntityRef, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed for the active callback.
    let Some(living) =
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_living_entity)
    else {
        return false;
    };
    let ids = armor_ids(living).join("\n");
    // SAFETY: the IDs live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(ids.as_bytes())) };
    true
}

/// Lets each distinct worn content item with a hurt hook change or cancel damage.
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
            let (entity, armor, worn) = {
                let hooks = lock(&HOOKS);
                let Some(hooks) = hooks.as_ref().filter(|hooks| !hooks.worn.is_empty()) else {
                    return;
                };
                let Some(entity) = server
                    .worlds
                    .load()
                    .iter()
                    .find_map(|world| world.get_entity_by_id(event.entity_id))
                else {
                    return;
                };
                let Some(living) = entity.get_living_entity() else {
                    return;
                };
                let player = entity.get_player().is_some();
                let armor = armor_ids(living);
                let mut worn: Vec<(String, abi::WornHurtFn)> = Vec::new();
                for key in &armor {
                    if let Some(&(callback, all_living)) = hooks.worn.get(key)
                        && (player || all_living)
                        && !worn.iter().any(|(id, _)| id == key)
                    {
                        worn.push((key.clone(), callback));
                    }
                }
                (entity, armor, worn)
            };
            if worn.is_empty() {
                return;
            }
            let ids = [0, 1, 2, 3].map(|slot| Str::new(armor[slot].as_bytes()));
            // `registry_key` is the death message id (`inFire`); this is `minecraft:in_fire`.
            let name = crate::mob_ai::damage_type_name(server, &event.damage_type);
            let Some(living) = entity.get_living_entity() else {
                return;
            };
            let world = living.entity.world.load_full();
            let fall = living.fall_distance.load();
            let base: &dyn EntityBase = entity.as_ref();
            for (item, callback) in worn {
                // SAFETY: the world, wearer and ids outlive this synchronous callback.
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
