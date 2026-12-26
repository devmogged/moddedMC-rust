//! Sounds, particles and mob effect admission.

use std::{mem::offset_of, sync::OnceLock};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
    entities::Entity, guard, s,
};

pub use abi::{BreathingState, EFFECT_IMMUNE_TO_ORDINARY_CURES, EFFECT_PREVENTS_AIR_RECOVERY};

#[derive(Clone, Copy)]
pub struct EffectBreathing(&'static abi::EffectBreathingV1);

pub fn require_breathing() -> Result<EffectBreathing, InterfaceUnavailable> {
    // SAFETY: v1 is the complete registered breathing capability.
    unsafe { crate::require_interface(abi::EFFECT_BREATHING, 1) }.map(EffectBreathing)
}

impl EffectBreathing {
    /// Configure a custom effect staged by this registry, before worlds start.
    pub fn configure(
        self,
        registry: &mut Registry<'_>,
        effect: &str,
        flags: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registry and identifier are borrowed synchronously.
        RegistrationError::from_code(unsafe { (self.0.configure)(registry.reg, s(effect), flags) })
    }

    pub fn state(self, entity: Entity<'_>) -> Option<BreathingState> {
        let mut out = BreathingState::default();
        // SAFETY: the entity and output are borrowed synchronously.
        unsafe { (self.0.state)(entity.raw(), &mut out) }.then_some(out)
    }

    /// Set the native effect counter in [-20, maximum], including for a living player.
    pub fn set_signed_air(self, entity: Entity<'_>, air: i32) -> bool {
        // SAFETY: the entity is borrowed synchronously.
        unsafe { (self.0.set_signed_air)(entity.raw(), air) }
    }
}

/// Return false to refuse a pending effect on a mod mob.
pub type EffectHandler = fn(World<'_>, Entity<'_>, &str, i32, u8) -> bool;
static EFFECT_HANDLER: OnceLock<EffectHandler> = OnceLock::new();

/// Independent native block destruction and explosion ignition options.
#[derive(Clone, Copy, Debug)]
pub struct CustomExplosionOptions {
    pub destroy: bool,
    pub fire: bool,
}

/// A native mob sound profile. None inherits the native sound or normal hurt
/// override. An explicitly empty key mutes the selected sound.
pub struct MobSoundProfile<'a> {
    pub ambient: Option<&'a str>,
    pub hurt: Option<&'a str>,
    pub death: Option<&'a str>,
    pub step: Option<&'a str>,
    pub blocking_hurt: Option<&'a str>,
    pub voice_volume: f32,
}

pub type ArrowTickHandler = fn(World<'_>, Entity<'_>, bool);
pub type ArrowImpactHandler = fn(World<'_>, Entity<'_>, Option<Entity<'_>>) -> bool;
static ARROW_LIFECYCLE: OnceLock<(ArrowTickHandler, ArrowImpactHandler)> = OnceLock::new();

unsafe extern "C" fn arrow_tick(world: abi::WorldRef, arrow: abi::EntityRef, impacted: bool) {
    guard("arrow tick", (), || {
        if let (Some((tick, _)), Some(world), Some(arrow)) = (
            ARROW_LIFECYCLE.get(),
            World::borrowed(world),
            Entity::borrowed(arrow),
        ) {
            tick(world, arrow, impacted);
        }
    });
}

unsafe extern "C" fn arrow_impact(
    world: abi::WorldRef,
    arrow: abi::EntityRef,
    target: abi::EntityRef,
) -> bool {
    guard("arrow impact", false, || {
        if let (Some((_, impact)), Some(world), Some(arrow)) = (
            ARROW_LIFECYCLE.get(),
            World::borrowed(world),
            Entity::borrowed(arrow),
        ) {
            return impact(world, arrow, Entity::borrowed(target));
        }
        false
    })
}

unsafe extern "C" fn effect_callback(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    effect: abi::Str,
    duration: i32,
    amplifier: u8,
) -> bool {
    guard("mob effect", true, || {
        let (Some(handler), Some(world), Some(mob)) = (
            EFFECT_HANDLER.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) else {
            return true;
        };
        // SAFETY: the effect registry id is borrowed for this callback.
        handler(world, mob, unsafe { effect.str() }, duration, amplifier)
    })
}

pub use abi::{
    SOUND_AMBIENT, SOUND_BLOCKS, SOUND_HOSTILE, SOUND_MASTER, SOUND_NEUTRAL, SOUND_PLAYERS,
    SOUND_RECORDS,
};

pub mod boss_bar_flags {
    pub const DARKEN_SKY: u8 = 1;
}

#[derive(Clone, Copy)]
pub struct Effects(InterfacePrefix<abi::EffectsV1>);

/// Authored positional cue, independent of a mob blast's physical rules.
pub struct ExplosionSound<'a> {
    pub id: &'a str,
    pub volume: f32,
    pub base_pitch: f32,
    pub pitch_spread: f32,
}

pub use abi::RegisteredCloudSpec;

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum CloudParticle {
    ColoredEffect = abi::CLOUD_PARTICLE_COLORED_EFFECT,
    SquidInk = abi::CLOUD_PARTICLE_SQUID_INK,
    GlowSquidInk = abi::CLOUD_PARTICLE_GLOW_SQUID_INK,
}

pub struct CloudTimedEffect<'a> {
    pub id: &'a str,
    pub ticks: i32,
    pub amplifier: u8,
}

pub struct RegisteredCloudGroup<'a> {
    pub effects: &'a [CloudTimedEffect<'a>],
    pub particle: CloudParticle,
    pub color: u32,
    pub lifetime: i32,
    pub radius: f32,
    pub wait: i32,
    pub reapply: i32,
}

impl Effects {
    pub fn require_registered_cloud_group(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, spawn_registered_cloud_group))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.spawn_registered_cloud_group",
                version: 1,
            })
    }

    /// Publish one loaded-chunk cloud, using one collision footprint and
    /// reapplication interval for the entire group of named effects.
    pub fn spawn_registered_cloud_group(
        self,
        world: World<'_>,
        position: [f64; 3],
        spec: &RegisteredCloudGroup<'_>,
    ) -> bool {
        if !(1..=abi::MAX_CLOUD_EFFECTS).contains(&spec.effects.len()) {
            return false;
        }
        let entries: Vec<_> = spec
            .effects
            .iter()
            .map(|effect| abi::CloudTimedEffect {
                id: s(effect.id),
                ticks: effect.ticks,
                amplifier: effect.amplifier,
            })
            .collect();
        let raw_spec = abi::RegisteredCloudGroupSpec {
            color: spec.color,
            lifetime: spec.lifetime,
            radius: spec.radius,
            wait: spec.wait,
            reapply: spec.reapply,
            particle: spec.particle as u8,
        };
        self.0
            .upto(offset_of!(abi::EffectsV1, spawn_registered_cloud_group))
            .is_some_and(|api| {
                // SAFETY: the suffix field was checked; all arrays and names live through this call.
                unsafe {
                    ((&raw const (*api).spawn_registered_cloud_group).read())(
                        world.raw(),
                        abi::Vec3(position),
                        &raw const raw_spec,
                        entries.as_ptr(),
                        entries.len(),
                    )
                }
            })
    }

    pub fn require_registered_cloud(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, spawn_registered_cloud))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.spawn_registered_cloud",
                version: 1,
            })
    }

    /// Publish a bounded native cloud with a registered timed effect and a stock color cue.
    /// This does not grant dropped-item destruction authority or an original custom particle.
    pub fn spawn_registered_cloud(
        self,
        world: World<'_>,
        position: [f64; 3],
        effect: &str,
        spec: &RegisteredCloudSpec,
    ) -> bool {
        self.0
            .upto(offset_of!(abi::EffectsV1, spawn_registered_cloud))
            .is_some_and(|api| {
                // SAFETY: checked field and synchronous borrows.
                unsafe {
                    ((&raw const (*api).spawn_registered_cloud).read())(
                        world.raw(),
                        abi::Vec3(position),
                        s(effect),
                        spec,
                    )
                }
            })
    }
}

pub use abi::EffectInstance;

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum EffectCategory {
    Beneficial = 0,
    Harmful = 1,
    Neutral = 2,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum EffectModifierOperation {
    AddValue = 0,
    AddMultipliedBase = 1,
    AddMultipliedTotal = 2,
}

pub struct EffectModifier<'a> {
    pub attribute: &'a str,
    pub id: &'a str,
    pub amount: f64,
    pub operation: EffectModifierOperation,
}

pub type CustomEffectTick = fn(World<'_>, Entity<'_>, EffectInstance) -> bool;
pub type CustomEffectHeal = fn(World<'_>, Entity<'_>, f32) -> bool;
static CUSTOM_EFFECT_HEALS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::BTreeMap<String, CustomEffectHeal>>,
> = std::sync::LazyLock::new(Default::default);
static CUSTOM_EFFECT_TICKS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::BTreeMap<String, CustomEffectTick>>,
> = std::sync::LazyLock::new(Default::default);

unsafe extern "C" fn custom_effect_tick(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    id: abi::Str,
    instance: EffectInstance,
) -> bool {
    guard("custom effect tick", false, || {
        // SAFETY: the effect id is borrowed for this callback.
        let id = unsafe { id.str() };
        let callback = CUSTOM_EFFECT_TICKS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .copied();
        match (callback, World::borrowed(world), Entity::borrowed(entity)) {
            (Some(callback), Some(world), Some(entity)) => callback(world, entity, instance),
            _ => false,
        }
    })
}

unsafe extern "C" fn custom_effect_heal(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    id: abi::Str,
    amount: f32,
) -> bool {
    guard("custom effect heal", true, || {
        // SAFETY: the effect id is borrowed for this callback.
        let id = unsafe { id.str() };
        let callback = CUSTOM_EFFECT_HEALS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .copied();
        match (callback, World::borrowed(world), Entity::borrowed(entity)) {
            (Some(callback), Some(world), Some(entity)) => callback(world, entity, amount),
            _ => true,
        }
    })
}

impl Effects {
    pub fn require_custom_effect_policy(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, set_living_health))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.custom_effect_policy",
                version: 1,
            })
    }

    /// Return false from the predicate to veto ordinary healing while this effect is active.
    /// Cure immunity applies to ordinary consumable clear-all effects, not explicit removal.
    pub fn custom_effect_policy(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        heal: CustomEffectHeal,
        cure_immune: bool,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, custom_effect_policy))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut callbacks = CUSTOM_EFFECT_HEALS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if callbacks.contains_key(id) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the ABI prefix was checked and the registration and ID are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).custom_effect_policy).read())(
                reg.reg,
                s(id),
                custom_effect_heal,
                cure_immune,
            )
        })?;
        callbacks.insert(id.to_owned(), heal);
        Ok(())
    }

    /// Direct health write for live living entities; bypasses heal events and clamps to maximum.
    pub fn set_living_health(self, entity: Entity<'_>, health: f32) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, set_living_health)) else {
            return false;
        };
        // SAFETY: the ABI prefix was checked and the entity is borrowed.
        unsafe { ((&raw const (*api).set_living_health).read())(entity.raw(), health) }
    }
    pub fn require_custom_effects(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, effect_instance))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.custom_effects",
                version: 1,
            })?;
        // Content negotiation requests registration before world/entity loading.
        crate::content::require()?;
        crate::entities::require()?;
        Ok(())
    }

    /// Register an actual server-side effect. Require content and entities in Mod::start
    /// for callback handles. Stock clients see attribute changes and particles, not a
    /// new effect-registry id or inventory icon. Return false from tick to end the effect.
    pub fn register_custom_effect(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        category: EffectCategory,
        color: u32,
        modifiers: &[EffectModifier<'_>],
        tick: CustomEffectTick,
    ) -> Result<(), RegistrationError> {
        self.require_custom_effects()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        let raw_modifiers: Vec<_> = modifiers
            .iter()
            .map(|m| abi::EffectModifier {
                attribute: s(m.attribute),
                id: s(m.id),
                amount: m.amount,
                operation: m.operation as u8,
            })
            .collect();
        let mut callbacks = CUSTOM_EFFECT_TICKS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if callbacks.contains_key(id) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the prefix is checked, and definition strings and modifier array are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).register_custom_effect).read())(
                reg.reg,
                s(id),
                category as u8,
                color,
                raw_modifiers.as_ptr(),
                raw_modifiers.len(),
                custom_effect_tick,
            )
        })?;
        callbacks.insert(id.to_owned(), tick);
        Ok(())
    }

    pub fn require_food_effects(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, set_food_exhaustion))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.food_effects",
                version: 1,
            })
    }

    /// Allow players with this effect to use ordinary food at full hunger.
    /// The effect must have been registered in the same registration.
    pub fn enable_full_hunger_food_use(
        self,
        registry: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, enable_full_hunger_food_use))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the prefix checks the field and the registration and ID are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).enable_full_hunger_food_use).read())(registry.reg, s(id))
        })
    }

    /// Read the natural regeneration gamerule in a player's world.
    pub fn natural_regeneration(self, player: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, natural_regeneration))?;
        // SAFETY: the prefix checks the field and the entity is borrowed for the call.
        Some(unsafe { ((&raw const (*api).natural_regeneration).read())(player.raw()) })
    }

    /// Set a player's exhaustion without creating an exhaustion event.
    pub fn set_food_exhaustion(self, player: Entity<'_>, exhaustion: f32) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, set_food_exhaustion)) else {
            return false;
        };
        // SAFETY: the prefix checks the field and the entity is borrowed for the call.
        unsafe { ((&raw const (*api).set_food_exhaustion).read())(player.raw(), exhaustion) }
    }

    /// Query either a vanilla or registered custom active effect.
    pub fn effect_instance(self, entity: Entity<'_>, id: &str) -> Option<EffectInstance> {
        let api = self.0.upto(offset_of!(abi::EffectsV1, effect_instance))?;
        let mut out = EffectInstance::default();
        // SAFETY: the prefix, entity, id and output are valid for the call.
        unsafe { ((&raw const (*api).effect_instance).read())(entity.raw(), s(id), &mut out) }
            .then_some(out)
    }
}

impl Effects {
    pub fn require_arrow_lifecycle(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, arrow_lifecycle))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::EFFECTS,
                version: 1,
            })
    }

    pub fn arrow_lifecycle(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        tick: ArrowTickHandler,
        impact: ArrowImpactHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, arrow_lifecycle))
            .ok_or(RegistrationError::InvalidDefinition)?;
        ARROW_LIFECYCLE
            .set((tick, impact))
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration and item id are borrowed, and the prefix was checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).arrow_lifecycle).read())(reg.reg, s(item), arrow_tick, arrow_impact)
        })
    }
}

/// Data carried by a particle. Block states are runtime ids from the content interface.
#[derive(Clone, Copy, Debug)]
pub enum ParticleOption<'a> {
    None,
    Item(&'a str),
    Block(u32),
    Dust { rgb: [u8; 3], scale: f32 },
    EntityEffect { argb: [u8; 4] },
}

pub fn require() -> Result<Effects, InterfaceUnavailable> {
    // SAFETY: the size check covers the published v1 prefix.
    unsafe {
        InterfacePrefix::require(
            abi::EFFECTS,
            1,
            offset_of!(abi::EffectsV1, play_entity_sound),
        )
    }
    .map(Effects)
}

/// The registered stop and regeneration tags, and a same-owner replacement state.
pub struct FlatMobTerrain<'a> {
    pub stop_tag: &'a str,
    pub regeneration_tag: &'a str,
    pub replacement_state: u32,
}

/// Native explosions that damage and push entities while preserving blocks.
#[derive(Clone, Copy)]
pub struct WorldExplosion(InterfacePrefix<abi::WorldExplosionV1>);

pub fn require_world_explosion() -> Result<WorldExplosion, InterfaceUnavailable> {
    // SAFETY: the size check covers the published v1 table.
    unsafe {
        InterfacePrefix::require(
            abi::WORLD_EXPLOSION,
            1,
            offset_of!(abi::WorldExplosionV1, explode_keep),
        )
    }
    .map(WorldExplosion)
}

impl WorldExplosion {
    /// Run a source-free explosion with native damage and knockback while preserving blocks.
    pub fn explode_keep(self, world: World<'_>, position: [f64; 3], power: f32) -> bool {
        // SAFETY: the table was size-checked and the world is borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).explode_keep).read())(
                world.raw(),
                abi::Vec3(position),
                power,
            )
        }
    }

    /// Require the optional native terrain-only blast used with authored entity effects.
    pub fn require_fluid_transparent_terrain(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::WorldExplosionV2, fluid_transparent_terrain))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:world_explosion.fluid_transparent_terrain",
                version: 1,
            })
    }

    /// Run fluid-transparent native terrain and loot effects without applying a
    /// second health or velocity edit to the affected entities.
    pub fn fluid_transparent_terrain(
        self,
        world: World<'_>,
        position: [f64; 3],
        power: f32,
        stop_tag: &str,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::WorldExplosionV2, fluid_transparent_terrain))
        else {
            return false;
        };
        let api = api.cast::<abi::WorldExplosionV2>();
        // SAFETY: this appended field was size-checked; the world and tag
        // remain borrowed for the synchronous native blast.
        unsafe {
            ((&raw const (*api).fluid_transparent_terrain).read())(
                world.raw(),
                abi::Vec3(position),
                power,
                crate::s(stop_tag),
            )
        }
    }

    /// Require native block-local explosion callbacks without another ray march.
    pub fn require_exact_cell(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::WorldExplosionV3, exact_cell_without_loot))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:world_explosion.exact_cell_without_loot",
                version: 1,
            })
    }

    /// Call the native explosion response of a selected, loaded block, without
    /// dropping its ordinary loot or applying area damage, knockback or fire.
    /// A stale cell or a native protection refusal makes no change.
    pub fn exact_cell_without_loot(
        self,
        world: World<'_>,
        pos: Pos,
        expected: u32,
        origin: [f64; 3],
        power: f32,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::WorldExplosionV3, exact_cell_without_loot))
        else {
            return false;
        };
        let api = api.cast::<abi::WorldExplosionV3>();
        // SAFETY: this appended callback was size-checked and the world is borrowed.
        unsafe {
            ((&raw const (*api).exact_cell_without_loot).read())(
                world.raw(),
                pos,
                expected,
                abi::Vec3(origin),
                power,
            )
        }
    }

    /// Require the bounded optional flat mob terrain profile.
    pub fn require_flat_mob_terrain(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::WorldExplosionV4, flat_mob_terrain_with))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:world_explosion.flat_mob_terrain_with",
                version: 1,
            })
    }

    /// Run the released flat, fluid-transparent terrain profile with an authored
    /// entity effect, tagged regeneration and supported native fire even when
    /// mob griefing keeps blocks. The replacement must belong to the named actor's
    /// registered owner. No ordinary entity hit or generic blast presentation.
    pub fn flat_mob_terrain_with<F: FnOnce()>(
        self,
        source: Entity<'_>,
        position: [f64; 3],
        power: f32,
        profile: FlatMobTerrain<'_>,
        effect: F,
    ) -> bool {
        unsafe extern "C" fn invoke<F: FnOnce()>(raw: *mut std::ffi::c_void) -> bool {
            guard("flat mob terrain impact", false, || {
                // SAFETY: the host borrows the closure synchronously.
                let Some(effect) = (unsafe { &mut *raw.cast::<Option<F>>() }).take() else {
                    return false;
                };
                effect();
                true
            })
        }
        let Some(api) = self
            .0
            .upto(offset_of!(abi::WorldExplosionV4, flat_mob_terrain_with))
        else {
            return false;
        };
        let api = api.cast::<abi::WorldExplosionV4>();
        let mut effect = Some(effect);
        let profile = abi::FlatMobTerrain {
            stop_tag: s(profile.stop_tag),
            regeneration_tag: s(profile.regeneration_tag),
            replacement_state: profile.replacement_state,
        };
        // SAFETY: the sized entry borrows all arguments through the synchronous call.
        unsafe {
            ((&raw const (*api).flat_mob_terrain_with).read())(
                source.raw(),
                abi::Vec3(position),
                power,
                &raw const profile,
                (&raw mut effect).cast(),
                invoke::<F>,
            )
        }
    }
}

impl Effects {
    /// Optional companion diagnostic payload; older hosts simply return false.
    pub fn debug_overlay(self, world: World<'_>, player: i32, payload: &[u8]) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, debug_overlay)) else {
            return false;
        };
        // SAFETY: checked prefix, borrowed world and bytes.
        unsafe {
            ((&raw const (*api).debug_overlay).read())(world.raw(), player, abi::Str::new(payload))
        }
    }

    pub fn debug_allowed(self, player: Entity<'_>) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, debug_allowed)) else {
            return false;
        };
        // SAFETY: checked prefix; player is borrowed for this call.
        unsafe { ((&raw const (*api).debug_allowed).read())(player.raw()) }
    }

    pub fn debug_ground_path(self, mob: Entity<'_>) -> Option<Vec<u8>> {
        unsafe extern "C" fn copy(ctx: *mut std::ffi::c_void, _: u64, value: abi::Str) {
            // SAFETY: the sink context and bytes live for the call.
            unsafe { (&mut *ctx.cast::<Vec<u8>>()).extend_from_slice(value.bytes()) };
        }
        let api = self.0.upto(offset_of!(abi::EffectsV1, debug_ground_path))?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: copy,
        };
        // SAFETY: checked prefix; the mob and sink are borrowed for this call.
        unsafe { ((&raw const (*api).debug_ground_path).read())(mob.raw(), sink) }.then_some(bytes)
    }

    pub fn debug_goals(self, mob: Entity<'_>) -> Option<Vec<u8>> {
        unsafe extern "C" fn copy(ctx: *mut std::ffi::c_void, _: u64, value: abi::Str) {
            // SAFETY: the sink context and bytes live for the call.
            unsafe { (&mut *ctx.cast::<Vec<u8>>()).extend_from_slice(value.bytes()) };
        }
        let api = self.0.upto(offset_of!(abi::EffectsV1, debug_goals))?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: copy,
        };
        // SAFETY: checked prefix; the mob and sink are borrowed for this call.
        unsafe { ((&raw const (*api).debug_goals).read())(mob.raw(), sink) }.then_some(bytes)
    }

    pub fn mob_experience_reward(self, mob: Entity<'_>) -> u32 {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, mob_experience_reward))
        else {
            return 0;
        };
        // SAFETY: checked prefix; the entity is borrowed for this call.
        unsafe { ((&raw const (*api).mob_experience_reward).read())(mob.raw()) }
    }

    pub fn experience_orb_value(self, orb: Entity<'_>) -> u32 {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, experience_orb_value))
        else {
            return 0;
        };
        // SAFETY: checked prefix; the entity is borrowed for this call.
        unsafe { ((&raw const (*api).experience_orb_value).read())(orb.raw()) }
    }

    /// Claim and discard an eligible live orb with this exact value. Credit the
    /// mod-side counter only on success; a stale or already claimed orb fails.
    pub fn absorb_experience_orb(self, orb: Entity<'_>, expected: u32) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, absorb_experience_orb))
        else {
            return false;
        };
        // SAFETY: checked prefix; the entity is borrowed for this call.
        unsafe { ((&raw const (*api).absorb_experience_orb).read())(orb.raw(), expected) }
    }

    pub fn require_orb_debit(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, debit_experience_orb))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.debit_experience_orb",
                version: 1,
            })
    }

    /// Read the value, count and exact total of a live orb, even during spawn grace.
    pub fn experience_orb_snapshot(self, orb: Entity<'_>) -> Option<abi::ExperienceOrbSnapshot> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, experience_orb_snapshot))?;
        let mut snapshot = abi::ExperienceOrbSnapshot::default();
        // SAFETY: checked prefix; the entity and output are borrowed for this call.
        unsafe { ((&raw const (*api).experience_orb_snapshot).read())(orb.raw(), &mut snapshot) }
            .then_some(snapshot)
    }

    /// Consume exactly `amount` XP if the snapshot matches; discard on full debit.
    pub fn debit_experience_orb(
        self,
        orb: Entity<'_>,
        expected: abi::ExperienceOrbSnapshot,
        amount: u64,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, debit_experience_orb))
        else {
            return false;
        };
        // SAFETY: checked prefix; the entity is borrowed for this call.
        unsafe { ((&raw const (*api).debit_experience_orb).read())(orb.raw(), expected, amount) }
    }

    pub fn require_custom_explosion(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, custom_explosion))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.custom_explosion",
                version: 1,
            })
    }

    /// Detonate a native explosion using custom resistance and damage exclusions.
    pub fn custom_explosion(
        self,
        source: Entity<'_>,
        position: [f64; 3],
        power: f32,
        destroy: bool,
        immune_states: &[u32],
        protected: &[i32],
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, custom_explosion)) else {
            return false;
        };
        // SAFETY: the checked interface and borrowed entity/slices live through the call.
        unsafe {
            ((&raw const (*api).custom_explosion).read())(
                source.raw(),
                abi::Vec3(position),
                power,
                destroy,
                immune_states.as_ptr(),
                immune_states.len(),
                protected.as_ptr(),
                protected.len(),
            )
        }
    }

    pub fn require_custom_explosion_fire(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, custom_explosion_with_fire))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.custom_explosion_with_fire",
                version: 1,
            })
    }

    /// Native custom explosion with independently controlled fire and destruction.
    pub fn custom_explosion_with_fire(
        self,
        source: Entity<'_>,
        position: [f64; 3],
        power: f32,
        options: CustomExplosionOptions,
        immune_states: &[u32],
        protected: &[i32],
    ) -> Option<bool> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, custom_explosion_with_fire))?;
        // SAFETY: the checked interface and borrowed entity/slices live through the call.
        Some(unsafe {
            ((&raw const (*api).custom_explosion_with_fire).read())(
                source.raw(),
                abi::Vec3(position),
                power,
                options.destroy,
                options.fire,
                immune_states.as_ptr(),
                immune_states.len(),
                protected.as_ptr(),
                protected.len(),
            )
        })
    }

    /// Spawn cosmetic vanilla lightning. Returns false on older hosts.
    pub fn spawn_visual_lightning(self, world: World<'_>, position: [f64; 3]) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, spawn_visual_lightning))
        else {
            return false;
        };
        // SAFETY: the table prefix was checked and the world is borrowed for this call.
        unsafe {
            ((&raw const (*api).spawn_visual_lightning).read())(world.raw(), abi::Vec3(position))
        }
    }

    /// Send a pack-defined particle to clients within radius. Count zero spawns
    /// one particle with velocity equal to spread times speed, as in Java.
    #[allow(clippy::too_many_arguments)]
    pub fn custom_particles(
        self,
        world: World<'_>,
        particle: &str,
        position: [f64; 3],
        spread: [f64; 3],
        speed: f32,
        count: u32,
        radius: f32,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, custom_particles)) else {
            return false;
        };
        // SAFETY: the table prefix is checked; world and particle are borrowed for this call.
        unsafe {
            ((&raw const (*api).custom_particles).read())(
                world.raw(),
                crate::s(particle),
                abi::Vec3(position),
                abi::Vec3(spread),
                speed,
                count,
                radius,
            )
        }
    }

    /// Send one directional pack particle to the player's companion.
    pub fn private_custom_particle(
        self,
        player: Entity<'_>,
        particle: &str,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, private_custom_particle))
        else {
            return false;
        };
        // SAFETY: the advertised table includes this field and the arguments are borrowed.
        unsafe {
            ((&raw const (*api).private_custom_particle).read())(
                player.raw(),
                crate::s(particle),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        }
    }

    pub fn require_custom_particles(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, custom_particles))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.custom_particles",
                version: 1,
            })
    }

    /// Require native mob explosions and scoreboard damage admission.
    pub fn require_mob_explosion(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, teams_allow_damage))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.mob_explosion",
                version: 1,
            })
    }

    pub fn require_queued_mob_explosion(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, queue_mob_explosion))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.queue_mob_explosion",
                version: 1,
            })
    }

    /// Accept a large native MOB blast durably. Retry with the same UUID after rejection.
    /// Repeating an accepted request acknowledges the same job without queuing it again.
    pub fn queue_mob_explosion(
        self,
        world: World<'_>,
        id: [u8; 16],
        position: [f64; 3],
        power: f32,
        fire: bool,
        owner: [u8; 16],
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, queue_mob_explosion)) else {
            return false;
        };
        // SAFETY: the world is live and the copied request uses the published ABI.
        unsafe {
            ((&raw const (*api).queue_mob_explosion).read())(
                world.raw(),
                &raw const id,
                abi::Vec3(position),
                power,
                fire,
                &raw const owner,
            )
        }
    }

    /// Native mob blast at a loaded center. Powers above 64 through 1453
    /// queue for bounded processing on current hosts. A full queue rejects
    /// the request. Zero power still dispatches the explosion event.
    pub fn mob_explosion(
        self,
        world: World<'_>,
        position: [f64; 3],
        power: f32,
        fire: bool,
        source: Option<i32>,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, mob_explosion)) else {
            return false;
        };
        // SAFETY: checked table prefix; the world is borrowed for this call.
        unsafe {
            ((&raw const (*api).mob_explosion).read())(
                world.raw(),
                abi::Vec3(position),
                power,
                fire,
                source.unwrap_or(-1),
            )
        }
    }

    /// Require the opt-in fluid-transparent, directly attributed mob blast.
    pub fn require_fluid_transparent_mob_explosion(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, fluid_transparent_mob_explosion))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.fluid_transparent_mob_explosion",
                version: 1,
            })
    }

    /// Dispatch at the loaded living mob's midpoint. Honors the world's mob
    /// griefing and drop-decay rules; never creates fire, credits a supplied
    /// owner, or removes fluid-bearing cells. No fallback on older hosts.
    pub fn fluid_transparent_mob_explosion(
        self,
        source: Entity<'_>,
        power: f32,
        stop_block_tag: &str,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, fluid_transparent_mob_explosion))
        else {
            return false;
        };
        // SAFETY: the borrowed actor and tag live for the synchronous call.
        unsafe {
            ((&raw const (*api).fluid_transparent_mob_explosion).read())(
                source.raw(),
                power,
                s(stop_block_tag),
            )
        }
    }

    /// Run the same loaded, protected mob blast with an authored positional
    /// cue in place of its generic sound. No change to particles, damage,
    /// terrain, griefing or source ownership. None means this tail is absent.
    pub fn fluid_transparent_mob_explosion_sound(
        self,
        source: Entity<'_>,
        power: f32,
        stop_block_tag: &str,
        sound: ExplosionSound<'_>,
    ) -> Option<bool> {
        let api = self.0.upto(offset_of!(
            abi::EffectsV1,
            fluid_transparent_mob_explosion_sound
        ))?;
        let sound = abi::ExplosionSound {
            id: s(sound.id),
            volume: sound.volume,
            base_pitch: sound.base_pitch,
            pitch_spread: sound.pitch_spread,
        };
        // SAFETY: the size-checked function borrows the actor, tag and cue for this call.
        Some(unsafe {
            ((&raw const (*api).fluid_transparent_mob_explosion_sound).read())(
                source.raw(),
                power,
                s(stop_block_tag),
                &sound,
            )
        })
    }

    /// Run a native explosion attributed to this entity, with explicit damage
    /// type, no fire, and no block destruction.
    pub fn entity_explosion_keep(
        self,
        source: Entity<'_>,
        position: [f64; 3],
        power: f32,
        damage_type: &str,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, entity_explosion_keep))
        else {
            return false;
        };
        // SAFETY: checked table prefix; source and damage type are borrowed for the call.
        unsafe {
            ((&raw const (*api).entity_explosion_keep).read())(
                source.raw(),
                abi::Vec3(position),
                power,
                s(damage_type),
            )
        }
    }

    /// Require native block explosions with an explicit damage type.
    /// Publish a short viewer-only camera pose for the player's current mount.
    pub fn mounted_view(self, player: Entity<'_>, action: &str, pose: abi::MountedView) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, mounted_view)) else {
            return false;
        };
        // SAFETY: the checked table contains the extension; all arguments are borrowed.
        unsafe { ((&raw const (*api).mounted_view).read())(player.raw(), action.into(), &pose) }
    }

    /// Advertise an eligible mounted Use action before the player presses Use.
    /// The companion still gives held items with a use animation priority.
    pub fn offer_mounted_use(self, player: Entity<'_>, action: &str) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, offer_mounted_use)) else {
            return false;
        };
        // SAFETY: the player and action are borrowed and the field is size-checked.
        unsafe { ((&raw const (*api).offer_mounted_use).read())(player.raw(), action.into()) }
    }

    pub fn require_boat_acceleration(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, boat_acceleration))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.boat_acceleration",
                version: 1,
            })
    }

    pub fn boat_acceleration(self, player: Entity<'_>, factor: f32) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, boat_acceleration)) else {
            return false;
        };
        // SAFETY: the checked table contains the extension; the entity is borrowed.
        unsafe { ((&raw const (*api).boat_acceleration).read())(player.raw(), factor) }
    }

    pub fn require_block_explosion(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, block_explosion))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.block_explosion",
                version: 1,
            })
    }

    /// Request a source-less block explosion with a registered damage type.
    pub fn block_explosion(
        self,
        world: World<'_>,
        position: [f64; 3],
        power: f32,
        fire: bool,
        damage_type: &str,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, block_explosion)) else {
            return false;
        };
        // SAFETY: checked table prefix; world and damage type are borrowed for the call.
        unsafe {
            ((&raw const (*api).block_explosion).read())(
                world.raw(),
                abi::Vec3(position),
                power,
                fire,
                crate::s(damage_type),
            )
        }
    }

    pub fn teams_allow_collision(self, entity: Entity<'_>, target: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, teams_allow_collision))?;
        // SAFETY: the field is size-checked and both entities are live for the call.
        Some(unsafe {
            ((&raw const (*api).teams_allow_collision).read())(entity.raw(), target.raw())
        })
    }

    pub fn teams_allow_damage(self, world: World<'_>, owner: i32, target: i32) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, teams_allow_damage)) else {
            return false;
        };
        // SAFETY: checked table prefix; the world is borrowed for this call.
        unsafe { ((&raw const (*api).teams_allow_damage).read())(world.raw(), owner, target) }
    }

    /// Require the effective PvP and player harm queries.
    pub fn require_pvp(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, can_harm_player))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.pvp",
                version: 1,
            })
    }

    /// Whether the server configuration and world's PvP gamerule permit PvP.
    /// Returns false on an older host.
    pub fn pvp_allowed(self, world: World<'_>) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, pvp_allowed)) else {
            return false;
        };
        // SAFETY: checked table prefix; the world is borrowed for this call.
        unsafe { ((&raw const (*api).pvp_allowed).read())(world.raw()) }
    }

    /// Whether two loaded players may engage in PvP under the server and team rules.
    /// Returns false for missing players or an older host.
    pub fn can_harm_player(self, world: World<'_>, attacker: i32, target: i32) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, can_harm_player)) else {
            return false;
        };
        // SAFETY: checked table prefix; the world is borrowed for this call.
        unsafe { ((&raw const (*api).can_harm_player).read())(world.raw(), attacker, target) }
    }

    pub fn require_projectile_owner(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, projectile_can_hit))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.projectile_can_hit",
                version: 1,
            })
    }

    pub fn projectile_left_owner(
        self,
        world: World<'_>,
        owner: i32,
        min: [f64; 3],
        max: [f64; 3],
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, projectile_left_owner))
        else {
            return false;
        };
        // SAFETY: checked table prefix; the world is borrowed for this call.
        unsafe {
            ((&raw const (*api).projectile_left_owner).read())(
                world.raw(),
                owner,
                abi::Vec3(min),
                abi::Vec3(max),
            )
        }
    }

    pub fn projectile_can_hit(
        self,
        world: World<'_>,
        owner: i32,
        target: i32,
        left_owner: bool,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, projectile_can_hit)) else {
            return false;
        };
        // SAFETY: checked table prefix; the world is borrowed for this call.
        unsafe {
            ((&raw const (*api).projectile_can_hit).read())(world.raw(), owner, target, left_owner)
        }
    }

    pub fn require_ignition(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, ignite_at))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.ignite_at",
                version: 1,
            })
    }

    pub fn ignite_at(self, world: World<'_>, position: Pos, volume: f32) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, ignite_at)) else {
            return false;
        };
        // SAFETY: checked table prefix; world is borrowed for this call.
        unsafe { ((&raw const (*api).ignite_at).read())(world.raw(), position, volume) }
    }

    pub fn require_active_effects(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, entity_chatter))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.active_effects",
                version: 1,
            })
    }

    /// Check membership in a status-effect tag from the entity's loaded server datapacks.
    pub fn status_effect_in_tag(self, entity: Entity<'_>, effect: &str, tag: &str) -> Option<bool> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, status_effect_in_tag))?;
        // SAFETY: the size-checked field borrows the entity and both names.
        Some(unsafe {
            ((*api).status_effect_in_tag)(entity.raw(), abi::Str::from(effect), abi::Str::from(tag))
        })
    }

    /// Return copied ids and category ordinals (0 beneficial, 1 harmful, 2 neutral).
    pub fn active_effects(self, entity: Entity<'_>) -> Option<Vec<(u64, String)>> {
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
            // SAFETY: the host calls this sink only while the local vector is live.
            let effects = unsafe { &mut *ctx.cast::<Vec<(u64, String)>>() };
            effects.push((key, unsafe { value.str() }.to_owned()));
        }
        let api = self.0.upto(offset_of!(abi::EffectsV1, active_effects))?;
        let mut effects = Vec::new();
        let out = abi::Sink {
            ctx: (&raw mut effects).cast(),
            put: collect,
        };
        // SAFETY: entity and sink are borrowed for this synchronous call.
        unsafe { ((&raw const (*api).active_effects).read())(entity.raw(), out) }.then_some(effects)
    }

    pub fn fall_distance(self, entity: Entity<'_>) -> Option<f32> {
        let api = self.0.upto(offset_of!(abi::EffectsV1, fall_distance))?;
        // SAFETY: entity is borrowed for this call.
        let value = unsafe { ((&raw const (*api).fall_distance).read())(entity.raw()) };
        value.is_finite().then_some(value)
    }

    pub fn entity_chatter(
        self,
        world: World<'_>,
        entity: i32,
        key: &str,
        name: &str,
        sound: &str,
        ttl: u32,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, entity_chatter)) else {
            return false;
        };
        // SAFETY: table prefix checked; all arguments are borrowed for this call.
        unsafe {
            ((&raw const (*api).entity_chatter).read())(
                world.raw(),
                entity,
                s(key),
                s(name),
                s(sound),
                ttl,
            )
        }
    }

    pub fn camera_impulse(
        self,
        world: World<'_>,
        entity: i32,
        origin: [f64; 3],
        radius: f32,
        intensity: f32,
        duration: u32,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, camera_impulse)) else {
            return false;
        };
        // SAFETY: table prefix checked and world borrowed for this call.
        unsafe {
            ((&raw const (*api).camera_impulse).read())(
                world.raw(),
                entity,
                abi::Vec3(origin),
                radius,
                intensity,
                duration,
            )
        }
    }

    pub fn screen_shake(
        self,
        world: World<'_>,
        entity: i32,
        radius: f32,
        intensity: f32,
        hold: u32,
        decay: f32,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, screen_shake)) else {
            return false;
        };
        // SAFETY: table prefix checked and world borrowed for this call.
        unsafe {
            ((&raw const (*api).screen_shake).read())(
                world.raw(),
                entity,
                radius,
                intensity,
                hold,
                decay,
            )
        }
    }

    pub fn player_afterimage(
        self,
        world: World<'_>,
        entity: i32,
        profile: u8,
        origin: [f64; 3],
        destination: [f64; 3],
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, player_afterimage)) else {
            return false;
        };
        // SAFETY: table prefix checked and world borrowed for this call.
        unsafe {
            ((&raw const (*api).player_afterimage).read())(
                world.raw(),
                entity,
                profile,
                abi::Vec3(origin),
                abi::Vec3(destination),
            )
        }
    }

    pub fn require_encounter_display(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, stop_music))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.stop_music",
                version: 1,
            })
    }

    /// Colors and styles are vanilla boss-event ordinals.
    #[allow(clippy::too_many_arguments)]
    pub fn boss_bar(
        self,
        world: World<'_>,
        player: i32,
        id: &str,
        title: &str,
        progress: f32,
        color: u8,
        style: u8,
        ttl: u32,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, boss_bar)) else {
            return false;
        };
        // SAFETY: table prefix checked; all data is borrowed for this call.
        unsafe {
            ((&raw const (*api).boss_bar).read())(
                world.raw(),
                player,
                s(id),
                s(title),
                progress,
                color,
                style,
                ttl,
            )
        }
    }

    pub fn remove_boss_bar(self, world: World<'_>, player: i32, id: &str) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, remove_boss_bar)) else {
            return false;
        };
        // SAFETY: table prefix checked; all data is borrowed for this call.
        unsafe { ((&raw const (*api).remove_boss_bar).read())(world.raw(), player, s(id)) }
    }

    /// Refresh each tick. A viewer sees the bar only while tracking the source.
    /// The default title is a JSON text component. A native custom name overrides it.
    #[allow(clippy::too_many_arguments)]
    pub fn tracked_boss_bar(
        self,
        world: World<'_>,
        source: Entity<'_>,
        id: &str,
        default_title: &str,
        progress: f32,
        color: u8,
        style: u8,
        flags: u8,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, tracked_boss_bar)) else {
            return false;
        };
        // SAFETY: table prefix checked; the source and text are borrowed for this call.
        unsafe {
            ((&raw const (*api).tracked_boss_bar).read())(
                world.raw(),
                source.raw(),
                s(id),
                s(default_title),
                progress,
                color,
                style,
                flags,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn loop_music(
        self,
        world: World<'_>,
        player: i32,
        key: &str,
        volume: f32,
        fade_in: f32,
        fade_out: f32,
        ttl: u32,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, loop_music)) else {
            return false;
        };
        // SAFETY: table prefix checked; all data is borrowed for this call.
        unsafe {
            ((&raw const (*api).loop_music).read())(
                world.raw(),
                player,
                s(key),
                volume,
                fade_in,
                fade_out,
                ttl,
            )
        }
    }

    pub fn stop_music(self, world: World<'_>, player: i32, key: &str) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, stop_music)) else {
            return false;
        };
        // SAFETY: table prefix checked; all data is borrowed for this call.
        unsafe { ((&raw const (*api).stop_music).read())(world.raw(), player, s(key)) }
    }

    pub fn require_block_animation(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, block_animation))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.block_animation",
                version: 1,
            })
    }

    /// Select a clip from the block overlay's companion rig descriptor.
    pub fn block_animation(self, world: World<'_>, pos: Pos, clip: &str) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, block_animation)) else {
            return false;
        };
        // SAFETY: the table prefix was checked and the clip is borrowed for this call.
        unsafe { ((&raw const (*api).block_animation).read())(world.raw(), pos, s(clip)) }
    }

    /// Require timed entity audio and carrier sound control.
    pub fn require_entity_audio(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, set_entity_silent))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.set_entity_silent",
                version: 1,
            })
    }

    /// Start a sound following the entity, stopping after duration ticks or on removal.
    #[allow(clippy::too_many_arguments)]
    pub fn start_entity_audio(
        self,
        world: World<'_>,
        entity: i32,
        key: &str,
        source: u8,
        volume: f32,
        pitch: f32,
        duration: u32,
        looping: bool,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, start_entity_audio)) else {
            return false;
        };
        // SAFETY: the table prefix was checked and the key is borrowed for this call.
        unsafe {
            ((&raw const (*api).start_entity_audio).read())(
                world.raw(),
                entity,
                s(key),
                source,
                volume,
                pitch,
                duration,
                looping,
            )
        }
    }

    pub fn stop_entity_audio(self, world: World<'_>, entity: i32, key: &str) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, stop_entity_audio)) else {
            return false;
        };
        // SAFETY: the table prefix was checked and the key is borrowed for this call.
        unsafe { ((&raw const (*api).stop_entity_audio).read())(world.raw(), entity, s(key)) }
    }

    pub fn set_entity_silent(self, world: World<'_>, entity: i32, silent: bool) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, set_entity_silent)) else {
            return false;
        };
        // SAFETY: the table prefix was checked.
        unsafe { ((&raw const (*api).set_entity_silent).read())(world.raw(), entity, silent) }
    }

    pub fn require_effect_flags(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, has_effect))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.has_effect",
                version: 1,
            })
    }

    /// Apply a vanilla effect with separate particle and icon visibility.
    #[allow(clippy::too_many_arguments)]
    pub fn add_effect_with_flags(
        self,
        entity: Entity<'_>,
        effect: &str,
        duration: i32,
        amplifier: u8,
        ambient: bool,
        show_particles: bool,
        show_icon: bool,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, add_effect_with_flags))
        else {
            return false;
        };
        // SAFETY: prefix checked and both handles are borrowed for this call.
        unsafe {
            ((&raw const (*api).add_effect_with_flags).read())(
                entity.raw(),
                s(effect),
                duration,
                amplifier,
                ambient,
                show_particles,
                show_icon,
            )
        }
    }

    pub fn has_effect(self, entity: Entity<'_>, effect: &str) -> Option<bool> {
        let api = self.0.upto(offset_of!(abi::EffectsV1, has_effect))?;
        // SAFETY: prefix checked and both handles are borrowed for this call.
        Some(unsafe { ((&raw const (*api).has_effect).read())(entity.raw(), s(effect)) })
    }

    /// Require the appended mob effect admission callback.
    pub fn require_effect_veto(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, on_effect))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.on_effect",
                version: 1,
            })
    }

    /// Register the mod's shared effect handler for a mob kind, after registering the mob.
    pub fn on_effect(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: EffectHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, on_effect)) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let _ = EFFECT_HANDLER.set(handler);
        // SAFETY: registration is live and the table size covers the appended function.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_effect).read())(reg.reg, s(kind), effect_callback)
        })
    }

    /// Require the appended parameterized-particle callback.
    pub fn require_particle_options(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, particles_with_options))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.particles_with_options",
                version: 1,
            })
    }

    /// Require full-stack item particles without changing the original particle options.
    pub fn require_item_stack_particles(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, item_stack_particles))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.item_stack_particles",
                version: 1,
            })
    }

    /// Emit item particles from the complete saved stack (see `crate::stacks`).
    /// The host projects native item identity and components into the Java packet.
    /// None broadcasts; Some targets a single loaded player. Count zero uses vanilla
    /// directional particle semantics. False for invalid input or an older host.
    #[allow(clippy::too_many_arguments)]
    pub fn item_stack_particles(
        self,
        world: World<'_>,
        stack: &[u8],
        position: [f64; 3],
        spread: [f64; 3],
        speed: f32,
        count: u32,
        viewer: Option<i32>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, item_stack_particles))
        else {
            return false;
        };
        if stack.is_empty() || stack.len() > abi::MAX_STACK_BYTES || viewer.is_some_and(|id| id < 0)
        {
            return false;
        }
        // SAFETY: checked table prefix; world and stack are borrowed for the call.
        unsafe {
            ((&raw const (*api).item_stack_particles).read())(
                world.raw(),
                abi::Str::new(stack),
                abi::Vec3(position),
                abi::Vec3(spread),
                speed,
                count,
                viewer.unwrap_or(-1),
            )
        }
    }

    /// Send a simple, item, block/falling_dust, or dust particle. Viewer None broadcasts.
    /// False on older hosts or for invalid options or viewer.
    #[allow(clippy::too_many_arguments)]
    pub fn particles_with_options(
        self,
        world: World<'_>,
        particle: &str,
        position: [f64; 3],
        spread: [f64; 3],
        speed: f32,
        count: u32,
        option: ParticleOption<'_>,
        viewer: Option<i32>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, particles_with_options))
        else {
            return false;
        };
        if viewer.is_some_and(|id| id < 0) {
            return false;
        }
        let mut options = abi::ParticleOptions {
            item: abi::Str::EMPTY,
            kind: abi::PARTICLE_SIMPLE,
            block_state: 0,
            rgb: 0,
            scale: 0.0,
        };
        match option {
            ParticleOption::None => {}
            ParticleOption::Item(id) => {
                options.kind = abi::PARTICLE_ITEM;
                options.item = crate::s(id);
            }
            ParticleOption::Block(state) => {
                options.kind = abi::PARTICLE_BLOCK;
                options.block_state = state;
            }
            ParticleOption::Dust {
                rgb: [r, g, b],
                scale,
            } => {
                options.kind = abi::PARTICLE_DUST;
                options.rgb = u32::from_be_bytes([0, r, g, b]);
                options.scale = scale;
            }
            ParticleOption::EntityEffect { argb } => {
                options.kind = abi::PARTICLE_ENTITY_EFFECT;
                options.rgb = u32::from_be_bytes(argb);
            }
        }
        // SAFETY: the checked table includes the callback; all references are borrowed for it.
        unsafe {
            ((&raw const (*api).particles_with_options).read())(
                world.raw(),
                crate::s(particle),
                abi::Vec3(position),
                abi::Vec3(spread),
                speed,
                count,
                options,
                viewer.unwrap_or(-1),
            )
        }
    }

    /// Require source-attributed vanilla game event emission.
    pub fn require_game_events(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, emit_game_event))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.emit_game_event",
                version: 1,
            })
    }

    /// Dispatch a vanilla game event to native listeners, optionally attributed to a
    /// loaded entity in this world. False for unsupported hosts or invalid inputs.
    pub fn emit_game_event(
        self,
        world: World<'_>,
        event: &str,
        position: [f64; 3],
        source: Option<i32>,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, emit_game_event)) else {
            return false;
        };
        // SAFETY: the checked table includes the callback; inputs are borrowed for the call.
        unsafe {
            ((&raw const (*api).emit_game_event).read())(
                world.raw(),
                s(event),
                abi::Vec3(position),
                source.unwrap_or(-1),
            )
        }
    }

    /// Require native mob sound replacement at registration.
    pub fn require_mob_sounds(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, mob_sounds))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.mob_sounds",
                version: 1,
            })
    }

    pub fn require_mob_sound_profile(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, mob_sound_profile))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.mob_sound_profile",
                version: 1,
            })
    }

    pub fn mob_sound_profile(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        sounds: &MobSoundProfile<'_>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, mob_sound_profile))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let key = |value: Option<&str>| {
            value.map_or(
                abi::Str {
                    ptr: std::ptr::null(),
                    len: 0,
                },
                s,
            )
        };
        let profile = abi::MobSoundProfile {
            ambient: key(sounds.ambient),
            hurt: key(sounds.hurt),
            death: key(sounds.death),
            step: key(sounds.step),
            blocking_hurt: key(sounds.blocking_hurt),
            voice_volume: sounds.voice_volume,
        };
        // SAFETY: the checked callback borrows the profile and keys for registration.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).mob_sound_profile).read())(reg.reg, s(kind), &profile)
        })
    }

    /// During registration, replace the native carrier's four sounds with namespaced
    /// sound keys. An empty key silences that particular sound. For the step sound,
    /// `abi::BLOCK_STEP_SOUND` uses the supporting block's native sound.
    pub fn mob_sounds(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        ambient: &str,
        hurt: &str,
        death: &str,
        step: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, mob_sounds))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the checked table includes the callback and all strings are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).mob_sounds).read())(
                reg.reg,
                s(kind),
                s(ambient),
                s(hurt),
                s(death),
                s(step),
            )
        })
    }

    /// Add alternate ambient and step sounds to a mob already configured
    /// with mob_sounds. The alternate pair plays for a matching custom name
    /// or when forced. Otherwise only ambient has a one-in-frequency chance
    /// of using it. A zero frequency disables random selection.
    #[allow(clippy::too_many_arguments)]
    pub fn alternate_mob_sounds(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        name_contains: &str,
        always: bool,
        ambient_frequency: u32,
        ambient: &str,
        step: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(offset_of!(abi::EffectsV1, alternate_mob_sounds))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the checked table includes the callback and the strings are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).alternate_mob_sounds).read())(
                reg.reg,
                s(kind),
                s(name_contains),
                always,
                ambient_frequency,
                s(ambient),
                s(step),
            )
        })
    }

    /// Vanilla `Level.playSound(null, ...)`. `source` is a `SOUND_*` id.
    pub fn play_sound(
        self,
        world: World<'_>,
        position: [f64; 3],
        sound: &str,
        source: u8,
        volume: f32,
        pitch: f32,
    ) -> bool {
        // SAFETY: the world and id are borrowed for the call.
        unsafe {
            ((&raw const (*self.0.ptr).play_sound).read())(
                world.raw(),
                abi::Vec3(position),
                abi::Str::new(sound.as_bytes()),
                source,
                volume,
                pitch,
            )
        }
    }

    /// Require the appended entity-sound callback.
    pub fn require_block_break_sound(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, play_block_break_sound))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.play_block_break_sound",
                version: 1,
            })
    }

    /// Play the captured state's material break sound even if the block has since changed.
    pub fn play_block_break_sound(
        self,
        world: World<'_>,
        position: [f64; 3],
        state: u32,
        source: u8,
        volume: f32,
        pitch: f32,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, play_block_break_sound))
        else {
            return false;
        };
        // SAFETY: the table field is size checked and the world is borrowed.
        unsafe {
            ((&raw const (*api).play_block_break_sound).read())(
                world.raw(),
                abi::Vec3(position),
                state,
                source,
                volume,
                pitch,
            )
        }
    }

    pub fn require_block_hit_sound(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, play_block_hit_sound))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.play_block_hit_sound",
                version: 1,
            })
    }

    /// Play the captured state's material hit sound even if the block has since changed.
    pub fn play_block_hit_sound(
        self,
        world: World<'_>,
        position: [f64; 3],
        state: u32,
        source: u8,
        volume: f32,
        pitch: f32,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(offset_of!(abi::EffectsV1, play_block_hit_sound))
        else {
            return false;
        };
        // SAFETY: the table field is size checked and the world is borrowed.
        unsafe {
            ((&raw const (*api).play_block_hit_sound).read())(
                world.raw(),
                abi::Vec3(position),
                state,
                source,
                volume,
                pitch,
            )
        }
    }

    /// Trigger a namespaced companion animation for the specified hand.
    pub fn held_item_animation(self, player: Entity<'_>, animation: &str, main_hand: bool) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, held_item_animation)) else {
            return false;
        };
        // SAFETY: the table field is size checked, and the player and animation ID are borrowed.
        unsafe {
            ((&raw const (*api).held_item_animation).read())(player.raw(), s(animation), main_hand)
        }
    }

    pub fn require_entity_sound(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EffectsV1, play_entity_sound))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.play_entity_sound",
                version: 1,
            })
    }

    pub fn require_player_sound(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::EffectsV1, play_player_sound))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:effects.play_player_sound",
                version: 1,
            })
    }

    /// Play a positional sound exclusively on this player's client.
    pub fn play_player_sound(
        self,
        player: Entity<'_>,
        position: [f64; 3],
        sound: &str,
        source: u8,
        volume: f32,
        pitch: f32,
    ) -> bool {
        let Some(api) = self.0.upto(offset_of!(abi::EffectsV1, play_player_sound)) else {
            return false;
        };
        // SAFETY: player and sound are borrowed for this synchronous call.
        unsafe {
            ((&raw const (*api).play_player_sound).read())(
                player.raw(),
                abi::Vec3(position),
                s(sound),
                source,
                volume,
                pitch,
            )
        }
    }

    /// Follow an entity's position. Stock Java clients stop the sound when it is removed.
    pub fn play_entity_sound(
        self,
        world: World<'_>,
        entity: i32,
        sound: &str,
        source: u8,
        volume: f32,
        pitch: f32,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EffectsV1, play_entity_sound))
        else {
            return false;
        };
        // SAFETY: the table reaches this callback and the world and ID are borrowed.
        unsafe {
            ((&raw const (*api).play_entity_sound).read())(
                world.raw(),
                entity,
                crate::s(sound),
                source,
                volume,
                pitch,
            )
        }
    }

    /// Vanilla `ServerLevel.sendParticles` for a particle without options.
    pub fn particles(
        self,
        world: World<'_>,
        particle: &str,
        position: [f64; 3],
        spread: [f64; 3],
        speed: f32,
        count: u32,
    ) -> bool {
        // SAFETY: the world and id are borrowed for the call.
        unsafe {
            ((&raw const (*self.0.ptr).particles).read())(
                world.raw(),
                abi::Str::new(particle.as_bytes()),
                abi::Vec3(position),
                abi::Vec3(spread),
                speed,
                count,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_mob_terrain_requires_complete_optional_suffix() {
        let table = |size| {
            WorldExplosion(InterfacePrefix {
                ptr: std::ptr::null(),
                size,
            })
        };
        let original = table(std::mem::size_of::<abi::WorldExplosionV3>());
        let truncated = table(std::mem::size_of::<abi::WorldExplosionV4>() - 1);
        let complete = table(std::mem::size_of::<abi::WorldExplosionV4>());
        assert!(original.require_exact_cell().is_ok());
        assert!(original.require_flat_mob_terrain().is_err());
        assert!(truncated.require_flat_mob_terrain().is_err());
        assert!(complete.require_flat_mob_terrain().is_ok());
    }
}
