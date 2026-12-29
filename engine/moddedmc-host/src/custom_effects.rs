//! Native server-only status effects. Registration is staged with the mod;
//! the engine owns application, stacking, expiration, saving and attributes.
mod tracked;

use std::{
    collections::HashMap,
    ptr,
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

use arc_swap::ArcSwap;
use rustc_hash::FxHashMap;

use moddedmc_api::abi::{self, Str, code};
use pumpkin_core::entity::{
    EntityBase,
    breath::DROWNING_INTERVAL,
    effect::{
        custom_effect_capacity, enable_consumable_cure_immunity, enable_full_hunger_food_use,
        register_custom_effect, resolve_status_effect, suppress_air_recovery_for,
    },
    player::Player,
};
use pumpkin_core::{
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
};
use pumpkin_data::{
    attributes::Attributes,
    data_component_impl::{Operation, combat::attribute_from_name},
    effect::{MobEffectCategory, Modifiers, StatusEffect},
    potion::Effect,
};
use pumpkin_protocol::java::client::play::CCustomPayload;
use std::sync::{Arc, Mutex};

const PROJECTION_CHANNEL: &str = "moddedmc:custom_effects";
const PROJECTION_VERSION: u8 = 1;
/// Maps subscribed players to `Some(natural_regeneration)` when their last sent projection
/// had zero custom effects, so idle 1 Hz ticks skip redundant JSON serialization & sends.
static PROJECTION_CLIENTS: LazyLock<Mutex<HashMap<uuid::Uuid, Option<bool>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_PROJECTION_CLIENTS: AtomicBool = AtomicBool::new(false);

pub struct Registration {
    id: String,
    category: MobEffectCategory,
    color: u32,
    modifiers: Vec<Modifier>,
    tick: abi::CustomEffectTickFn,
    allows_full_hunger_food: bool,
    policy: Option<(abi::CustomEffectHealFn, bool)>,
    breathing: u8,
}

struct Modifier {
    attribute: &'static Attributes,
    id: String,
    amount: f64,
    operation: Operation,
}

static CALLBACKS: LazyLock<ArcSwap<FxHashMap<String, abi::CustomEffectTickFn>>> =
    LazyLock::new(|| ArcSwap::from_pointee(FxHashMap::default()));
static HAS_CALLBACKS: AtomicBool = AtomicBool::new(false);
// Older native admission events carry the registered definition's translation key,
// not its registry ID. Preserve the exact pair reported by the native registry.
// A collision cannot identify either definition and must not invoke a mob's veto.
type AdmissionKeys = FxHashMap<&'static str, Option<&'static str>>;
static ADMISSION_KEYS: LazyLock<ArcSwap<AdmissionKeys>> =
    LazyLock::new(|| ArcSwap::from_pointee(AdmissionKeys::default()));

fn insert_admission_key(keys: &mut AdmissionKeys, translation: &'static str, id: &'static str) {
    keys.entry(translation)
        .and_modify(|existing| *existing = None)
        .or_insert(Some(id));
}

pub fn admission_id(translation: &str) -> Option<&'static str> {
    if !HAS_CALLBACKS.load(Ordering::Acquire) {
        return None;
    }
    ADMISSION_KEYS.load().get(translation).copied().flatten()
}

#[test]
fn admission_keys_require_one_exact_native_registration() {
    let mut keys = AdmissionKeys::default();
    insert_admission_key(
        &mut keys,
        "effect.example.parts.value",
        "example:parts.value",
    );
    assert_eq!(
        keys.get("effect.example.parts.value"),
        Some(&Some("example:parts.value"))
    );
    assert!(!keys.contains_key("effect.example.parts"));
    insert_admission_key(
        &mut keys,
        "effect.example.parts.value",
        "example.parts:value",
    );
    assert_eq!(keys.get("effect.example.parts.value"), Some(&None));
}

static HEAL_POLICIES: LazyLock<ArcSwap<FxHashMap<String, abi::CustomEffectHealFn>>> =
    LazyLock::new(|| ArcSwap::from_pointee(FxHashMap::default()));
static HAS_HEAL_POLICIES: AtomicBool = AtomicBool::new(false);
static COMMIT_LOCK: Mutex<()> = Mutex::new(());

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
        allows_full_hunger_food: false,
        policy: None,
        breathing: 0,
    });
    code::OK
}

pub unsafe extern "C" fn allow_full_hunger_food(reg: abi::Reg, id: Str) -> i32 {
    if crate::native::SERVER.get().is_some() || id.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and ID are borrowed for the call.
    let (staging, id) = unsafe { (crate::native::staging(reg), id.str()) };
    let Some(effect) = staging
        .custom_effects
        .iter_mut()
        .find(|effect| effect.id == id)
    else {
        return code::INVALID_DEFINITION;
    };
    effect.allows_full_hunger_food = true;
    code::OK
}

pub static BREATHING: abi::EffectBreathingV1 = abi::EffectBreathingV1 {
    size: size_of::<abi::EffectBreathingV1>(),
    configure: configure_breathing,
    state: breathing_state,
    set_signed_air,
};

unsafe extern "C" fn configure_breathing(reg: abi::Reg, id: Str, flags: u8) -> i32 {
    const ALLOWED: u8 = abi::EFFECT_PREVENTS_AIR_RECOVERY | abi::EFFECT_IMMUNE_TO_ORDINARY_CURES;
    if crate::native::SERVER.get().is_some() || id.len > 256 || flags == 0 || flags & !ALLOWED != 0
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and ID are borrowed for the call.
    let (staging, id) = unsafe { (crate::native::staging(reg), id.str()) };
    let Some(effect) = staging
        .custom_effects
        .iter_mut()
        .find(|effect| effect.id == id)
    else {
        return code::INVALID_DEFINITION;
    };
    if effect.breathing != 0 {
        return code::DUPLICATE_ID;
    }
    effect.breathing = flags;
    code::OK
}

unsafe extern "C" fn breathing_state(raw: abi::EntityRef, out: *mut abi::BreathingState) -> bool {
    // SAFETY: the entity and output are borrowed for the call.
    let (Some(base), Some(out)) = (unsafe { crate::content::entity(raw) }, unsafe {
        out.as_mut()
    }) else {
        return false;
    };
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    let player = base.get_player();
    *out = abi::BreathingState {
        air: player.map_or_else(
            || living.entity.air_supply.load(Ordering::Relaxed),
            |player| player.breath_manager.air_supply.load(Ordering::Relaxed),
        ),
        maximum: base.get_max_air_supply(),
        can_breathe_underwater: base
            .get_mob()
            .is_some_and(pumpkin_core::entity::mob::Mob::can_breathe_underwater),
        water_breathing_effect: living.has_effect(&StatusEffect::WATER_BREATHING)
            || living.has_effect(&StatusEffect::CONDUIT_POWER),
        invulnerable_player: player.is_some_and(|player| {
            player
                .abilities
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .invulnerable
        }),
    };
    true
}

unsafe extern "C" fn set_signed_air(raw: abi::EntityRef, air: i32) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(base) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    if !(-DROWNING_INTERVAL..=base.get_max_air_supply()).contains(&air) {
        return false;
    }
    if let Some(player) = base.get_player() {
        player.breath_manager.set_effect_air_supply(player, air);
    } else if let Some(living) = base.get_living_entity() {
        living.entity.set_air_supply(air);
    } else {
        return false;
    }
    true
}

pub unsafe extern "C" fn policy(
    reg: abi::Reg,
    id: Str,
    heal: abi::CustomEffectHealFn,
    cure_immune: bool,
) -> i32 {
    if crate::native::SERVER.get().is_some() || id.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: registration and ID are borrowed for the call.
    let (staging, id) = unsafe { (crate::native::staging(reg), id.str()) };
    let Some(effect) = staging
        .custom_effects
        .iter_mut()
        .find(|effect| effect.id == id)
    else {
        return code::INVALID_DEFINITION;
    };
    if effect.policy.is_some() {
        return code::DUPLICATE_ID;
    }
    effect.policy = Some((heal, cure_immune));
    code::OK
}

pub fn has_heal_policies() -> bool {
    HAS_HEAL_POLICIES.load(Ordering::Acquire)
}

pub fn allows_heal(entity: &dyn EntityBase, amount: f32) -> bool {
    if !HAS_HEAL_POLICIES.load(Ordering::Acquire) {
        return true;
    }
    let Some(living) = entity.get_living_entity() else {
        return true;
    };
    let callbacks: Vec<_> = {
        let policies = HEAL_POLICIES.load();
        if policies.is_empty() {
            return true;
        }
        let active = crate::lock(&living.active_effects);
        if active.is_empty() {
            return true;
        }
        active
            .keys()
            .filter_map(|effect| {
                let id = effect.minecraft_name;
                policies.get(id).map(|callback| (id, *callback))
            })
            .collect()
    };
    let world = entity.get_entity().world.load_full();
    callbacks.into_iter().all(|(id, callback)| {
        // SAFETY: the entity, world and effect ID remain live for the synchronous call.
        unsafe {
            callback(
                ptr::from_ref(world.as_ref()).cast(),
                ptr::from_ref(&entity).cast(),
                Str::new(id.as_bytes()),
                amount,
            )
        }
    })
}

pub unsafe extern "C" fn set_living_health(raw: abi::EntityRef, health: f32) -> bool {
    if !health.is_finite() || health <= 0.0 {
        return false;
    }
    // SAFETY: the entity is borrowed for the call.
    let Some(base) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    if living.health.load() <= 0.0 {
        return false;
    }
    if let Some(player) = base.get_player() {
        player.set_health(health);
    } else {
        living.set_health(health);
    }
    true
}

pub unsafe extern "C" fn natural_regeneration(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this call.
    unsafe { crate::content::entity(raw) }
        .and_then(EntityBase::get_player)
        .is_some_and(|player| {
            player
                .world()
                .level_info
                .load()
                .game_rules
                .natural_health_regeneration
        })
}

pub unsafe extern "C" fn set_food_exhaustion(raw: abi::EntityRef, exhaustion: f32) -> bool {
    if !exhaustion.is_finite() || exhaustion < 0.0 {
        return false;
    }
    // SAFETY: the entity is borrowed for this call.
    let Some(player) = unsafe { crate::content::entity(raw) }.and_then(EntityBase::get_player)
    else {
        return false;
    };
    player.set_food_exhaustion(exhaustion);
    true
}

pub fn available(entries: &[Registration]) -> bool {
    entries.len() <= custom_effect_capacity()
        && entries
            .iter()
            .all(|entry| resolve_status_effect(&entry.id).is_none())
}

pub fn commit(entries: Vec<Registration>) {
    if entries.is_empty() {
        return;
    }
    let _guard = crate::lock(&COMMIT_LOCK);
    let mut callbacks = (**CALLBACKS.load()).clone();
    let mut admission_keys = (**ADMISSION_KEYS.load()).clone();
    let mut heal_policies = (**HEAL_POLICIES.load()).clone();
    let mut heal_changed = false;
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
            particle: None,
        };
        if let Some(effect) = register_custom_effect(definition) {
            insert_admission_key(
                &mut admission_keys,
                effect.translation_key,
                effect.minecraft_name,
            );
            if entry.allows_full_hunger_food {
                enable_full_hunger_food_use(effect);
            }
            if entry.breathing & abi::EFFECT_PREVENTS_AIR_RECOVERY != 0 {
                suppress_air_recovery_for(effect);
            }
            if entry.breathing & abi::EFFECT_IMMUNE_TO_ORDINARY_CURES != 0 {
                enable_consumable_cure_immunity(effect);
            }
            if let Some((heal, cure_immune)) = entry.policy {
                if cure_immune {
                    enable_consumable_cure_immunity(effect);
                }
                heal_policies.insert(entry.id.clone(), heal);
                heal_changed = true;
            }
            callbacks.insert(entry.id, entry.tick);
        } else {
            tracing::error!(
                "moddedmc: failed to commit prevalidated effect {}",
                entry.id
            );
        }
    }
    if heal_changed {
        let has_heals = !heal_policies.is_empty();
        HEAL_POLICIES.store(Arc::new(heal_policies));
        HAS_HEAL_POLICIES.store(has_heals, Ordering::Release);
    }
    let has_callbacks = !callbacks.is_empty();
    ADMISSION_KEYS.store(Arc::new(admission_keys));
    CALLBACKS.store(Arc::new(callbacks));
    HAS_CALLBACKS.store(has_callbacks, Ordering::Release);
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
    if !HAS_CALLBACKS.load(Ordering::Acquire) {
        return true;
    }
    let callback = CALLBACKS
        .load()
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

pub fn registered_ids() -> Vec<String> {
    let mut ids: Vec<String> = CALLBACKS.load().keys().cloned().collect();
    ids.sort();
    ids
}

pub fn attach(server: &Server) {
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            Arc::new(ProjectionRequest),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(
            Arc::new(ProjectionLeave),
            EventPriority::Normal,
            None,
        );
}

#[derive(serde::Serialize)]
struct ProjectionEntry<'a> {
    id: &'a str,
    duration: i32,
    amplifier: u8,
    ambient: bool,
    particles: bool,
    icon: bool,
    #[serde(rename = "allowsFullHungerFood")]
    allows_full_hunger_food: bool,
}

#[derive(serde::Serialize)]
struct ProjectionPayload<'a> {
    version: u8,
    effects: Vec<ProjectionEntry<'a>>,
    #[serde(rename = "naturalRegeneration")]
    natural_regeneration: bool,
}

pub fn project(server: &Server, tick: u64) {
    if !tick.is_multiple_of(20) {
        return;
    }
    tracked::project(server);
    if !HAS_PROJECTION_CLIENTS.load(Ordering::Acquire) {
        return;
    }
    let clients = crate::lock(&PROJECTION_CLIENTS).clone();
    if clients.is_empty() {
        return;
    }
    for world in server.worlds.load().iter() {
        for player in world.players.load().iter() {
            if let Some(&last_empty_regen) = clients.get(&player.gameprofile.id) {
                send_projection(player, last_empty_regen);
            }
        }
    }
}

fn send_projection(player: &Player, last_empty_regen: Option<bool>) {
    let Ok(effects) = player.living_entity.active_effects.try_lock() else {
        return;
    };
    let natural_regeneration = player
        .world()
        .level_info
        .load()
        .game_rules
        .natural_health_regeneration;
    let entries: Vec<ProjectionEntry<'_>> = effects
        .values()
        .filter(|effect| pumpkin_core::entity::effect::is_custom_effect(effect.effect_type))
        .map(|effect| ProjectionEntry {
            id: effect.effect_type.minecraft_name,
            duration: effect.duration,
            amplifier: effect.amplifier,
            ambient: effect.ambient,
            particles: effect.show_particles,
            icon: effect.show_icon,
            allows_full_hunger_food: pumpkin_core::entity::effect::allows_full_hunger_food_use(
                effect.effect_type,
            ),
        })
        .collect();
    if entries.is_empty() && last_empty_regen == Some(natural_regeneration) {
        return;
    }
    let next_state = entries.is_empty().then_some(natural_regeneration);
    let Ok(bytes) = serde_json::to_vec(&ProjectionPayload {
        version: PROJECTION_VERSION,
        effects: entries,
        natural_regeneration,
    }) else {
        return;
    };
    drop(effects);
    if let Some(slot) = crate::lock(&PROJECTION_CLIENTS).get_mut(&player.gameprofile.id) {
        *slot = next_state;
    }
    player.try_send_client_packet(&CCustomPayload::new(PROJECTION_CHANNEL, &bytes));
}

struct ProjectionRequest;
impl EventRwHandler<PlayerCustomPayloadEvent> for ProjectionRequest {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel == PROJECTION_CHANNEL {
                match event.data.as_ref() {
                    [PROJECTION_VERSION, 0] => {
                        crate::lock(&PROJECTION_CLIENTS).insert(event.player.gameprofile.id, None);
                        HAS_PROJECTION_CLIENTS.store(true, Ordering::Release);
                        send_projection(&event.player, None);
                    }
                    [PROJECTION_VERSION, 1] => tracked::subscribe(event.player.gameprofile.id),
                    _ => {}
                }
            }
        })
    }
}

struct ProjectionLeave;
impl EventRwHandler<PlayerLeaveEvent> for ProjectionLeave {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let has_clients = {
                let mut clients = crate::lock(&PROJECTION_CLIENTS);
                clients.remove(&event.player.gameprofile.id);
                !clients.is_empty()
            };
            HAS_PROJECTION_CLIENTS.store(has_clients, Ordering::Release);
            tracked::leave(event.player.gameprofile.id);
        })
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
