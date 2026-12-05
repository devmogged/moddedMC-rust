//! Native server-only status effects. Registration is staged with the mod;
//! the engine owns application, stacking, expiration, saving and attributes.
use std::{
    collections::BTreeMap,
    ptr,
    sync::{LazyLock, RwLock},
};

use moddedmc_api::abi::{self, Str, code};
use pumpkin_core::entity::{
    EntityBase,
    effect::{custom_effect_capacity, register_custom_effect, resolve_status_effect},
};
use pumpkin_data::{
    attributes::Attributes,
    data_component_impl::{Operation, combat::attribute_from_name},
    effect::{MobEffectCategory, Modifiers, StatusEffect},
    potion::Effect,
};

pub struct Registration {
    id: String,
    category: MobEffectCategory,
    color: u32,
    modifiers: Vec<Modifier>,
    tick: abi::CustomEffectTickFn,
}

struct Modifier {
    attribute: &'static Attributes,
    id: String,
    amount: f64,
    operation: Operation,
}

static CALLBACKS: LazyLock<RwLock<BTreeMap<String, abi::CustomEffectTickFn>>> =
    LazyLock::new(Default::default);

pub unsafe extern "C" fn register(
    reg: abi::Reg,
    id: Str,
    category: u8,
    color: u32,
    modifiers: *const abi::EffectModifier,
    count: usize,
    tick: abi::CustomEffectTickFn,
) -> i32 {
    if crate::native::SERVER.get().is_some()
        || color > 0xffffff
        || count > 32
        || (count != 0 && modifiers.is_null())
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and definition bytes are live for the call.
    let staging = unsafe { crate::native::staging(reg) };
    // SAFETY: the caller supplies the identifier bytes for this registration call.
    let id = unsafe { id.str() };
    if id.len() > 256 || !crate::valid_id(id) {
        return code::INVALID_DEFINITION;
    }
    let category = match category {
        0 => MobEffectCategory::Beneficial,
        1 => MobEffectCategory::Harmful,
        2 => MobEffectCategory::Neutral,
        _ => return code::INVALID_DEFINITION,
    };
    if staging.custom_effects.iter().any(|entry| entry.id == id)
        || resolve_status_effect(id).is_some()
    {
        return code::DUPLICATE_ID;
    }
    let mut parsed = Vec::<Modifier>::with_capacity(count);
    for index in 0..count {
        // SAFETY: the caller supplies count readable definitions.
        let modifier = unsafe { &*modifiers.add(index) };
        // SAFETY: the strings are borrowed during registration.
        let Some(attribute) = attribute_from_name(unsafe { modifier.attribute.str() }) else {
            return code::INVALID_DEFINITION;
        };
        // SAFETY: the modifier identifier is borrowed for registration.
        let modifier_id = unsafe { modifier.id.str() };
        if modifier_id.len() > 256
            || !crate::valid_id(modifier_id)
            || !modifier.amount.is_finite()
            || !((modifier.amount * 256.0).is_finite())
            || parsed
                .iter()
                .any(|m| m.attribute == attribute && m.id == modifier_id)
        {
            return code::INVALID_DEFINITION;
        }
        let operation = match modifier.operation {
            0 => Operation::AddValue,
            1 => Operation::AddMultipliedBase,
            2 => Operation::AddMultipliedTotal,
            _ => return code::INVALID_DEFINITION,
        };
        parsed.push(Modifier {
            attribute,
            id: modifier_id.to_owned(),
            amount: modifier.amount,
            operation,
        });
    }
    staging.custom_effects.push(Registration {
        id: id.to_owned(),
        category,
        color,
        modifiers: parsed,
        tick,
    });
    code::OK
}

pub fn available(entries: &[Registration]) -> bool {
    entries.len() <= custom_effect_capacity()
        && entries
            .iter()
            .all(|entry| resolve_status_effect(&entry.id).is_none())
}

pub fn commit(entries: Vec<Registration>) {
    let mut callbacks = crate::write(&CALLBACKS);
    for entry in entries {
        let name: &'static str = Box::leak(entry.id.clone().into_boxed_str());
        let translation_key =
            Box::leak(format!("effect.{}", name.replace(':', ".")).into_boxed_str());
        let modifiers = entry
            .modifiers
            .into_iter()
            .map(|m| Modifiers {
                attribute: m.attribute,
                id: Box::leak(m.id.into_boxed_str()),
                base_value: m.amount,
                operation: m.operation,
            })
            .collect::<Vec<_>>();
        let definition = StatusEffect {
            minecraft_name: name,
            id: 0,
            category: entry.category,
            color: entry.color as i32,
            translation_key,
            attribute_modifiers: Box::leak(modifiers.into_boxed_slice()),
            instantaneous: false,
            apply_sound: None,
            fade_in_ticks: 0,
            fade_out_ticks: 0,
            fade_out_threshold_ticks: 0,
        };
        if register_custom_effect(definition).is_some() {
            callbacks.insert(entry.id, entry.tick);
        } else {
            tracing::error!(
                "moddedmc: failed to commit prevalidated effect {}",
                entry.id
            );
        }
    }
}

const fn view(effect: &Effect) -> abi::EffectInstance {
    abi::EffectInstance {
        duration: effect.duration,
        amplifier: effect.amplifier,
        ambient: effect.ambient,
        show_particles: effect.show_particles,
        show_icon: effect.show_icon,
    }
}

pub fn tick(entity: &dyn EntityBase, effect: &Effect) -> bool {
    let callback = crate::read(&CALLBACKS)
        .get(effect.effect_type.minecraft_name)
        .copied();
    let Some(callback) = callback else {
        return true;
    };
    let world = entity.get_entity().world.load_full();
    // SAFETY: all handles and effect id are borrowed for this synchronous call.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&entity).cast(),
            Str::new(effect.effect_type.minecraft_name.as_bytes()),
            view(effect),
        )
    }
}

pub unsafe extern "C" fn instance(
    raw: abi::EntityRef,
    id: Str,
    out: *mut abi::EffectInstance,
) -> bool {
    // SAFETY: the entity, id and output are borrowed for the call.
    let (Some(living), Some(effect_type), Some(out)) = (
        unsafe { crate::content::entity(raw) }.and_then(EntityBase::get_living_entity),
        resolve_status_effect(unsafe { id.str() }),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    let Some(effect) = living.get_effect(effect_type) else {
        return false;
    };
    *out = view(&effect);
    true
}
