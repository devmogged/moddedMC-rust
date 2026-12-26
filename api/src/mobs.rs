//! Mob types for mods: register one carried by a vanilla mob, spawn it, and keep the mod's state
//! on each mob across restarts.

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
    entities::Entity, guard, s,
};

pub use abi::{
    PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD, PLAYER_INPUT_JUMP, PLAYER_INPUT_LEFT,
    PLAYER_INPUT_RIGHT, PLAYER_INPUT_SNEAK, PLAYER_INPUT_SPRINT,
};

#[derive(Clone, Copy)]
pub struct VanillaMobAdvancements(&'static abi::VanillaMobAdvancementsV1);

/// Request startup-only extension of existing native advancement requirement groups.
pub fn require_vanilla_advancements() -> Result<VanillaMobAdvancements, InterfaceUnavailable> {
    // SAFETY: this is the complete version-one startup table.
    unsafe { crate::require_interface(abi::VANILLA_MOB_ADVANCEMENTS, 1) }
        .map(VanillaMobAdvancements)
}

impl VanillaMobAdvancements {
    /// Add one already staged mob to Monster Hunter/Monsters Hunted and/or Two by Two.
    /// The exact kind, rather than the carrier, becomes its criterion name.
    pub fn set_membership(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        monster_hunter: bool,
        two_by_two: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the kind is borrowed for this synchronous registration.
        RegistrationError::from_code(unsafe {
            (self.0.set_membership)(reg.reg, s(kind), monster_hunter, two_by_two)
        })
    }
}

/// Most bytes a mob's saved state may hold.
pub const MAX_STATE: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub struct VillagerReputation(&'static abi::VillagerReputationV1);

#[derive(Clone, Copy)]
pub struct MerchantOffers(&'static abi::MerchantOffersV1);

pub fn require_merchant_offers() -> Result<MerchantOffers, InterfaceUnavailable> {
    // SAFETY: this is the published complete merchant offers table.
    unsafe { crate::require_interface(abi::MERCHANT_OFFERS, 1) }.map(MerchantOffers)
}

impl MerchantOffers {
    /// Count the live native offers, generating a merchant's initial offers if needed.
    pub fn count(self, merchant: Entity<'_>) -> usize {
        // SAFETY: the borrowed merchant remains live during the call.
        unsafe { (self.0.count)(merchant.raw()) }
    }

    /// Commit one use only if `accept` admits the exact current base cost and result.
    /// `accept` may update the consumer's state and must not reenter merchant operations.
    pub fn accept_use<F: FnOnce(&[u8], &[u8]) -> bool>(
        self,
        merchant: Entity<'_>,
        index: usize,
        accept: F,
    ) -> bool {
        unsafe extern "C" fn visit<F: FnOnce(&[u8], &[u8]) -> bool>(
            ctx: *mut std::ffi::c_void,
            cost: abi::Str,
            result: abi::Str,
        ) -> bool {
            crate::guard("merchant offer use", false, || {
                // SAFETY: the callback and both stack snapshots live through this visit.
                let callback = unsafe { &mut *ctx.cast::<Option<F>>() };
                callback.take().is_some_and(|accept| {
                    // SAFETY: the host lends both stack snapshots through the callback.
                    unsafe { accept(cost.bytes(), result.bytes()) }
                })
            })
        }
        let mut callback = Some(accept);
        // SAFETY: the merchant and callback remain live for the synchronous call.
        unsafe {
            (self.0.accept_use)(
                merchant.raw(),
                index,
                (&raw mut callback).cast(),
                visit::<F>,
            )
        }
    }
}

pub fn require_villager_reputation() -> Result<VillagerReputation, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { crate::require_interface(abi::VILLAGER_REPUTATION, 1) }.map(VillagerReputation)
}

impl VillagerReputation {
    /// Weighted native gossip reputation; None for unsupported entities.
    pub fn reputation(self, villager: Entity<'_>, player: Entity<'_>) -> Option<i32> {
        let mut value = 0;
        // SAFETY: both entity references and the output are borrowed for the call.
        unsafe { (self.0.reputation)(villager.raw(), player.raw(), &mut value) }.then_some(value)
    }
}

pub use abi::MobMoveTarget;
pub use abi::carrier_behavior;

#[derive(Clone, Copy)]
pub struct MobLifecycle(InterfacePrefix<abi::MobLifecycleV1>);

pub type TickHandler = fn(World<'_>, Entity<'_>);
pub type TravelHandler = fn(World<'_>, Entity<'_>, [f64; 3]) -> Option<[f64; 3]>;
static MOB_TICK: OnceLock<TickHandler> = OnceLock::new();
static MOB_TRAVEL: OnceLock<TravelHandler> = OnceLock::new();

pub fn require_lifecycle() -> Result<MobLifecycle, InterfaceUnavailable> {
    // SAFETY: the original lifecycle table is a stable prefix.
    unsafe {
        InterfacePrefix::require(
            abi::MOB_LIFECYCLE,
            1,
            std::mem::size_of::<abi::MobLifecycleV1>(),
        )
    }
    .map(MobLifecycle)
}

#[derive(Clone, Copy)]
pub struct MobBehavior(&'static abi::MobLifecycleV1Control);

pub type MoveControlHandler = fn(World<'_>, Entity<'_>, Option<MobMoveTarget>) -> bool;
static MOVE_CONTROL: OnceLock<MoveControlHandler> = OnceLock::new();

pub fn require_behavior() -> Result<MobBehavior, InterfaceUnavailable> {
    // SAFETY: the table size includes the move control and experience fields.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(MobBehavior)
}

unsafe extern "C" fn move_control(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    waypoint: *const MobMoveTarget,
) -> bool {
    guard("mob move control", false, || {
        let (Some(callback), Some(world), Some(mob)) = (
            MOVE_CONTROL.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) else {
            return false;
        };
        // SAFETY: the optional waypoint is borrowed for this synchronous call.
        callback(world, mob, unsafe { waypoint.as_ref() }.copied())
    })
}

impl MobBehavior {
    /// Override the controller tick for this kind. True skips carrier steering
    /// while preserving ordinary travel, collision and look/jump ticks.
    pub fn configure_move_control(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: MoveControlHandler,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*MOVE_CONTROL.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and identifier are borrowed. The trampoline is static.
        RegistrationError::from_code(unsafe {
            (self.0.configure_move_control)(reg.reg, s(kind), move_control)
        })
    }

    /// Set the native experience drop amount for a registered species.
    pub fn set_experience_reward(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        reward: u32,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and identifier are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.set_experience_reward)(reg.reg, s(kind), reward)
        })
    }
}

#[derive(Clone, Copy)]
pub struct MobPolicies(&'static abi::MobLifecycleV1Policies);

pub fn require_policies() -> Result<MobPolicies, InterfaceUnavailable> {
    // SAFETY: this is the size-checked extension to the published lifecycle table.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(MobPolicies)
}

impl MobPolicies {
    /// Set whether a registered species ignites in sunlight.
    pub fn set_daylight_burning(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        enabled: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and identifier are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.set_daylight_burning)(reg.reg, s(kind), enabled)
        })
    }

    /// Set a registered species' base XP and retain native equipment bonuses.
    pub fn set_base_experience_reward(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        reward: u32,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and identifier are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.set_base_experience_reward)(reg.reg, s(kind), reward)
        })
    }
}

#[derive(Clone, Copy)]
pub struct MobEnvironment(&'static abi::MobLifecycleV1Environment);

pub fn require_environment() -> Result<MobEnvironment, InterfaceUnavailable> {
    // SAFETY: this is the size-checked extension to the published lifecycle table.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(MobEnvironment)
}

impl MobEnvironment {
    /// Let a registered species stand on the stable source surface of a fluid family.
    /// Call once per family; flowing variants share its identity. This does not create
    /// a collision shape underwater or supply automatic buoyancy.
    pub fn add_standing_fluid(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        fluid: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and identifiers are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.add_standing_fluid)(reg.reg, s(kind), s(fluid))
        })
    }

    /// Set whether fluid currents push a registered species (`Entity.isPushedByFluid`).
    pub fn set_pushed_by_fluids(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        pushed: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and identifier are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.set_pushed_by_fluids)(reg.reg, s(kind), pushed)
        })
    }

    /// Make a registered species immune to ignition, fire and lava damage.
    pub fn set_fire_immune(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and identifier are borrowed for this call.
        RegistrationError::from_code(unsafe { (self.0.set_fire_immune)(reg.reg, s(kind)) })
    }
}

#[derive(Clone, Copy)]
pub struct MobPush(&'static abi::MobLifecycleV1Push);

pub fn require_push() -> Result<MobPush, InterfaceUnavailable> {
    // SAFETY: require_interface checks the size of the extended lifecycle table.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(MobPush)
}

impl MobPush {
    /// Exclude both kinds from one another's living push and cramming candidates.
    /// Both must already be staged by this mod. Repeat a kind to exclude its peers.
    pub fn exclude_pair(
        self,
        reg: &mut Registry<'_>,
        first: &str,
        second: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: both identifiers and the registration are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.exclude_push_pair)(reg.reg, s(first), s(second))
        })
    }
}

#[derive(Clone, Copy)]
pub struct WitchCarrier(&'static abi::MobLifecycleV1WitchCarrier);

pub fn require_witch_carrier() -> Result<WitchCarrier, InterfaceUnavailable> {
    // SAFETY: require_interface negotiates the full appended table by size.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(WitchCarrier)
}

impl WitchCarrier {
    /// Keep rendering as a Witch but leave the staged logical kind's hand to its authored
    /// actions instead of native Witch self-drinking. Ordinary Witches and other native
    /// behavior are unchanged. The kind must already be staged with the Witch carrier.
    pub fn suppress_self_drink(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the staged registry and logical kind are borrowed for the registration.
        RegistrationError::from_code(unsafe {
            (self.0.suppress_witch_self_drink)(reg.reg, s(kind))
        })
    }
}

#[derive(Clone, Copy)]
pub struct MobFallDamageReduction(&'static abi::MobLifecycleV1FallDamageReduction);

pub fn require_fall_damage_reduction() -> Result<MobFallDamageReduction, InterfaceUnavailable> {
    // SAFETY: require_interface negotiates the complete appended table by size.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(MobFallDamageReduction)
}

impl MobFallDamageReduction {
    /// Reduce the already calculated physical fall integer, before native positivity,
    /// landing sound and damage. Raw DamageType::FALL attacks are unchanged.
    pub fn configure(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        reduction: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the staged registry and logical kind are borrowed for registration.
        RegistrationError::from_code(unsafe {
            (self.0.set_fall_damage_reduction)(reg.reg, s(kind), reduction)
        })
    }
}

unsafe extern "C" fn lifecycle_tick(world: abi::WorldRef, mob: abi::EntityRef) {
    guard("mob lifecycle tick", (), || {
        if let (Some(callback), Some(world), Some(mob)) = (
            MOB_TICK.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) {
            callback(world, mob);
        }
    });
}

unsafe extern "C" fn lifecycle_travel(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    input: *mut abi::Vec3,
) -> bool {
    guard("mob lifecycle travel", false, || {
        // SAFETY: the host borrows a live input vector for this callback.
        let (Some(callback), Some(world), Some(mob), Some(input)) = (
            MOB_TRAVEL.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
            unsafe { input.as_mut() },
        ) else {
            return false;
        };
        let Some(next) = callback(world, mob, input.0) else {
            return false;
        };
        if !next.into_iter().all(f64::is_finite) {
            return false;
        }
        input.0 = next;
        true
    })
}

#[derive(Clone, Copy)]
pub struct MobPhysics(&'static abi::MobLifecycleV1Physics);

pub use abi::MobPose;

pub type TravelOverride = fn(World<'_>, Entity<'_>, [f64; 3]) -> bool;
static MOB_PHYSICS: OnceLock<TravelOverride> = OnceLock::new();

pub fn require_physics() -> Result<MobPhysics, InterfaceUnavailable> {
    // SAFETY: this is the size-checked extension to the published table.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(MobPhysics)
}

unsafe extern "C" fn travel_override(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    input: abi::Vec3,
) -> bool {
    guard("mob travel override", false, || {
        let (Some(callback), Some(world), Some(mob)) = (
            MOB_PHYSICS.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) else {
            return false;
        };
        callback(world, mob, input.0)
    })
}

impl MobPhysics {
    /// Provide the complete movement step for a registered kind. Returning false
    /// falls back to the configured travel input handler or the native carrier.
    pub fn configure(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: TravelOverride,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*MOB_PHYSICS.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registration and identifier are borrowed. The trampoline is static.
        RegistrationError::from_code(unsafe {
            (self.0.configure_physics)(reg.reg, s(kind), travel_override)
        })
    }

    /// Set the native pose independently of its travel and gravity policies.
    pub fn set_pose(self, mob: Entity<'_>, pose: MobPose) -> bool {
        // SAFETY: the mob is borrowed for this call.
        unsafe { (self.0.set_pose)(mob.raw(), pose as u8) }
    }

    /// Enable or disable native movement collision for this mod mob.
    pub fn set_no_physics(self, mob: Entity<'_>, enabled: bool) -> bool {
        // SAFETY: the mob is borrowed for this call.
        unsafe { (self.0.set_no_physics)(mob.raw(), enabled) }
    }

    /// Add yaw-relative input to velocity using vanilla input normalization.
    pub fn move_relative(self, mob: Entity<'_>, input: [f64; 3], speed: f64) -> bool {
        // SAFETY: the mob is borrowed for this call.
        unsafe { (self.0.move_relative)(mob.raw(), abi::Vec3(input), speed) }
    }

    pub fn block_slipperiness(self, world: World<'_>, pos: crate::Pos) -> Option<f32> {
        // SAFETY: the world is borrowed for this call.
        let value = unsafe { (self.0.block_slipperiness)(world.raw(), pos) };
        value.is_finite().then_some(value)
    }

    /// Read the current movement-control speed and native jump flag.
    pub fn travel_state(self, mob: Entity<'_>) -> Option<abi::MobTravelState> {
        let mut state = abi::MobTravelState::default();
        // SAFETY: the entity and output are borrowed for the call.
        unsafe { (self.0.travel_state)(mob.raw(), &raw mut state) }.then_some(state)
    }
}

impl MobLifecycle {
    /// Configure a mob type staged by this mod. Each callback is shared among the
    /// types in this library; it can inspect the mob's kind to dispatch.
    pub fn configure(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        suppress: u8,
        tick: Option<TickHandler>,
        travel: Option<TravelHandler>,
    ) -> Result<(), RegistrationError> {
        // The trampolines borrow both tables before the mod's first callback.
        if tick.is_some() || travel.is_some() {
            crate::content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
            crate::entities::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        }
        if (suppress & carrier_behavior::SLIME != 0 && require_behavior().is_err())
            || tick.is_some_and(|f| !std::ptr::fn_addr_eq(*MOB_TICK.get_or_init(|| f), f))
            || travel.is_some_and(|f| !std::ptr::fn_addr_eq(*MOB_TRAVEL.get_or_init(|| f), f))
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: the registration and kind are borrowed; trampolines are static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).configure).read())(
                reg.reg,
                s(kind),
                suppress,
                tick.map(|_| lifecycle_tick as abi::MobTickFn),
                travel.map(|_| lifecycle_travel as abi::MobTravelFn),
            )
        })
    }

    /// Signed native age in ticks, or None for non-ageable entities.
    pub fn age(self, entity: Entity<'_>) -> Option<i32> {
        let mut age = 0;
        // SAFETY: the entity and output are borrowed for this call.
        unsafe { ((&raw const (*self.0.ptr).age).read())(entity.raw(), &mut age) }.then_some(age)
    }

    /// Plain name, including a custom name if present.
    pub fn name(self, entity: Entity<'_>) -> Option<String> {
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the entity and sink are borrowed for this call.
        if unsafe { ((&raw const (*self.0.ptr).name).read())(entity.raw(), sink) } {
            String::from_utf8(bytes).ok()
        } else {
            None
        }
    }

    /// The base value, before modifiers.
    pub fn attribute_base(self, entity: Entity<'_>, attribute: &str) -> Option<f64> {
        let mut value = 0.0;
        // SAFETY: the entity, identifier and output are borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).attribute_base).read())(
                entity.raw(),
                s(attribute),
                &mut value,
            )
        }
        .then_some(value)
    }

    /// Native NoAI flag; None on older hosts or non-mobs.
    pub fn no_ai(self, entity: Entity<'_>) -> Option<bool> {
        let api: &abi::MobLifecycleV1Classification =
            unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.ok()?;
        let mut value = false;
        // SAFETY: the appended field is size-checked and arguments are borrowed.
        unsafe { (api.no_ai)(entity.raw(), &mut value) }.then_some(value)
    }

    pub fn require_monster_class(self) -> Result<(), InterfaceUnavailable> {
        if self.0.size < size_of::<abi::MobLifecycleV1Classification>() {
            return Err(InterfaceUnavailable {
                name: "moddedmc:mob_lifecycle.monster_class",
                version: 1,
            });
        }
        Ok(())
    }

    /// Native Monster classification; registered logical species may differ from their carrier.
    pub fn monster_class(self, entity: Entity<'_>) -> Option<bool> {
        let api: &abi::MobLifecycleV1Classification =
            unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.ok()?;
        let mut value = false;
        // SAFETY: the appended field is size-checked and arguments are borrowed.
        unsafe { (api.monster_class)(entity.raw(), &mut value) }.then_some(value)
    }
}

/// Query the native Monster spawn category, including ghasts, slimes and phantoms.
#[derive(Clone, Copy)]
pub struct MonsterCategory(&'static abi::MobLifecycleV1MonsterCategory);

pub fn require_monster_category() -> Result<MonsterCategory, InterfaceUnavailable> {
    // SAFETY: this is the size-checked lifecycle suffix with the category query.
    unsafe { crate::require_interface(abi::MOB_LIFECYCLE, 1) }.map(MonsterCategory)
}

impl MonsterCategory {
    pub fn contains(self, entity: Entity<'_>) -> bool {
        // SAFETY: the entity is borrowed for the call.
        unsafe { (self.0.monster_category)(entity.raw()) }
    }
}

#[derive(Clone, Copy)]
pub struct MobPresentation(InterfacePrefix<abi::MobPresentationV1>);

/// A model-part sample relative to the authored/keyframed pose.
#[derive(Clone, Copy, Debug)]
pub struct MobPart<'a> {
    pub name: &'a str,
    pub translation: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub uv_scale: [f32; 2],
    pub visible: bool,
}

impl<'a> MobPart<'a> {
    pub const fn new(name: &'a str) -> Self {
        Self {
            name,
            translation: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
            uv_scale: [1.0; 2],
            visible: true,
        }
    }
}

pub fn require_presentation() -> Result<MobPresentation, InterfaceUnavailable> {
    // SAFETY: the original table ends immediately before set_parts.
    unsafe {
        InterfacePrefix::require(
            abi::MOB_PRESENTATION,
            1,
            std::mem::offset_of!(abi::MobPresentationV1, set_parts),
        )
    }
    .map(MobPresentation)
}

/// Compact seeded scatter of repeated visual parts. All coordinates are relative
/// to the model and the instance range is one-based and inclusive.
#[derive(Clone, Copy, Debug)]
pub struct MobScatter<'a> {
    pub part: &'a str,
    pub first: u32,
    pub last: u32,
    pub previous_last: u32,
    pub seed: u32,
    pub ticks: u32,
    pub progress: f32,
    pub spread: f32,
    pub bob: f32,
    pub basis: [f32; 9],
    pub origin: [f32; 3],
    pub scale: [f32; 3],
}

impl MobPresentation {
    /// Publish the mod's named visual pose and variant, at most 64 ASCII bytes each.
    /// Repeating the same pair does not restart its animation. Empty names mean default.
    pub fn set(self, world: World<'_>, mob: Entity<'_>, pose: &str, variant: &str) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobPresentationV1, set))
        else {
            return false;
        };
        // SAFETY: all handles and names are borrowed for the call.
        unsafe { ((&raw const (*api).set).read())(world.raw(), mob.raw(), s(pose), s(variant)) }
    }

    pub fn require_parts(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobPresentationV1, set_parts))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_presentation.set_parts",
                version: 1,
            })
    }

    /// Publish bounded named part transforms; missing parts use the authored pose.
    pub fn set_parts(self, world: World<'_>, mob: Entity<'_>, parts: &[MobPart<'_>]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobPresentationV1, set_parts))
        else {
            return false;
        };
        if parts.len() > abi::MAX_MOB_PART_TRANSFORMS {
            return false;
        }
        let raw: Vec<_> = parts
            .iter()
            .map(|part| abi::MobPartTransform {
                name: s(part.name),
                translation: part.translation,
                rotation: part.rotation,
                scale: part.scale,
                uv_scale: part.uv_scale,
                visible: part.visible,
            })
            .collect();
        // SAFETY: the slice, names and live handles are borrowed for this call.
        unsafe {
            ((&raw const (*api).set_parts).read())(world.raw(), mob.raw(), raw.as_ptr(), raw.len())
        }
    }

    pub fn require_scatter(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobPresentationV1, set_scatter))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_presentation.set_scatter",
                version: 1,
            })
    }

    /// Publish a compact scatter of repeated instances; None clears the previous sample.
    pub fn set_scatter(
        self,
        world: World<'_>,
        mob: Entity<'_>,
        scatter: Option<&MobScatter<'_>>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobPresentationV1, set_scatter))
        else {
            return false;
        };
        let raw = scatter.map(|sample| abi::MobPartScatter {
            part: s(sample.part),
            first: sample.first,
            last: sample.last,
            previous_last: sample.previous_last,
            seed: sample.seed,
            ticks: sample.ticks,
            progress: sample.progress,
            spread: sample.spread,
            bob: sample.bob,
            basis: sample.basis,
            origin: sample.origin,
            scale: sample.scale,
        });
        // SAFETY: the optional scatter, its part name, and live handles are borrowed for the call.
        unsafe {
            ((&raw const (*api).set_scatter).read())(
                world.raw(),
                mob.raw(),
                raw.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct JuvenileRetention(&'static abi::JuvenileRetentionV1);

pub fn require_juvenile_retention() -> Result<JuvenileRetention, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::JUVENILE_RETENTION, 1) }.map(JuvenileRetention)
}

impl JuvenileRetention {
    pub fn enable(self, registry: &mut Registry<'_>) {
        // SAFETY: the registration is live for the call.
        unsafe { (self.0.enable)(registry.reg) }
    }

    /// True for an unmarked ageable baby or tadpole.
    pub fn eligible(self, entity: Entity<'_>) -> bool {
        // SAFETY: the entity is borrowed for the call.
        unsafe { (self.0.retain)(entity.raw(), false) }
    }

    /// Apply the persistent marker once, rechecking eligibility.
    pub fn retain(self, entity: Entity<'_>) -> bool {
        // SAFETY: the entity is borrowed for the call.
        unsafe { (self.0.retain)(entity.raw(), true) }
    }
}

#[derive(Clone, Copy)]
pub struct CustomBreeding(&'static abi::CustomBreedingV1);

pub fn require_custom_breeding() -> Result<CustomBreeding, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::CUSTOM_BREEDING, 1) }.map(CustomBreeding)
}

impl CustomBreeding {
    /// Enable persistent age and love for a species whose mod supplies the mating goal.
    pub fn enable(self, registry: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
        // SAFETY: registration and kind remain live during the call.
        RegistrationError::from_code(unsafe { (self.0.enable)(registry.reg, s(kind)) })
    }

    /// Finish courtship without spawning a child. Only create the egg on success.
    /// A cancelled breeding event consumes love and applies the normal cooldown.
    pub fn finish_pair(self, parent: Entity<'_>, mate: Entity<'_>, experience: u8) -> bool {
        // SAFETY: both entities are borrowed for the call.
        unsafe { (self.0.finish_pair)(parent.raw(), mate.raw(), experience) }
    }
}

#[derive(Clone, Copy)]
pub struct PigLitters(&'static abi::PigLittersV1);

pub fn require_pig_litters() -> Result<PigLitters, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::PIG_LITTERS, 1) }.map(PigLitters)
}

impl PigLitters {
    /// Set inclusive counts. A bonus range also enables golden carrot feeding and temptation.
    pub fn set_litter(
        self,
        registry: &mut Registry<'_>,
        [low, high]: [u32; 2],
        bonus: Option<[u32; 2]>,
    ) -> Result<(), RegistrationError> {
        let [min, max] = bonus.unwrap_or_default();
        // SAFETY: registration remains live during the call.
        RegistrationError::from_code(unsafe {
            (self.0.set_litter)(registry.reg, low, high, bonus.is_some(), min, max)
        })
    }
}

#[derive(Clone, Copy)]
pub struct ArmorStands(&'static abi::ArmorStandsV1);

pub fn require_armor_stands() -> Result<ArmorStands, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::ARMOR_STANDS, 1) }.map(ArmorStands)
}

impl ArmorStands {
    /// Give new armor stands arms unless explicitly overridden by saved data.
    pub fn enable_arms(self, registry: &mut Registry<'_>) {
        // SAFETY: registration remains live during the call.
        unsafe { (self.0.enable_arms)(registry.reg) }
    }
}

#[derive(Clone, Copy)]
pub struct EquineSwimming(&'static abi::EquineSwimmingV1);

pub fn require_equine_swimming() -> Result<EquineSwimming, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::EQUINE_SWIMMING, 1) }.map(EquineSwimming)
}

impl EquineSwimming {
    /// Apply upward displacement per tick while riding an equine over water.
    pub fn set_lift(
        self,
        registry: &mut Registry<'_>,
        distance: f64,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration stays live for this call.
        RegistrationError::from_code(unsafe { (self.0.set_lift)(registry.reg, distance) })
    }
}

#[derive(Clone, Copy)]
pub struct MobDeathRules(&'static abi::MobDeathRulesV1);

pub fn require_mob_death_rules() -> Result<MobDeathRules, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::MOB_DEATH_RULES, 1) }.map(MobDeathRules)
}

impl MobDeathRules {
    /// Kill living vexes when their loaded summoner dies.
    pub fn vexes_die_with_owner(self, registry: &mut Registry<'_>) {
        // SAFETY: registration remains live during this call.
        unsafe { (self.0.vexes_die_with_owner)(registry.reg) }
    }

    /// Always convert villagers killed by zombies on Normal or Hard.
    pub fn guaranteed_villager_infection(self, registry: &mut Registry<'_>) {
        // SAFETY: registration remains live during this call.
        unsafe { (self.0.guaranteed_villager_infection)(registry.reg) }
    }
}

#[derive(Clone, Copy)]
pub struct SlimeSplits(&'static abi::SlimeSplitsV1);

pub fn require_slime_splits() -> Result<SlimeSplits, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::SLIME_SPLITS, 1) }.map(SlimeSplits)
}

impl SlimeSplits {
    /// Change the offspring of vanilla slimes killed by this damage type.
    pub fn magma_on(
        self,
        registry: &mut Registry<'_>,
        damage: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and damage id live through the call.
        RegistrationError::from_code(unsafe { (self.0.magma_on)(registry.reg, s(damage)) })
    }
}

#[derive(Clone, Copy)]
pub struct RegisteredSlimeSplits(&'static abi::SlimeSplitsV2);

pub fn require_registered_slime_splits() -> Result<RegisteredSlimeSplits, InterfaceUnavailable> {
    // SAFETY: this requests the complete, versioned child-preparation table.
    unsafe { crate::require_interface(abi::SLIME_SPLITS, 2) }.map(RegisteredSlimeSplits)
}

impl RegisteredSlimeSplits {
    /// Prepare a young member of the dying parent's registered species. The
    /// child keeps the original persistence, rich name, NoAI and invulnerability.
    /// No child is published if initialization refuses it.
    pub fn spawn_child<F>(
        self,
        parent: Entity<'_>,
        position: [f64; 3],
        initialize: F,
    ) -> Option<i32>
    where
        F: for<'child> FnOnce(Entity<'child>) -> bool,
    {
        unsafe extern "C" fn call<F>(context: *mut std::ffi::c_void, raw: abi::EntityRef) -> bool
        where
            F: for<'child> FnOnce(Entity<'child>) -> bool,
        {
            guard("registered slime offspring", false, || {
                // SAFETY: the host borrows the context and unspawned child for this call.
                let context = unsafe { &mut *context.cast::<Option<F>>() };
                let (Some(callback), Some(entity)) = (context.take(), Entity::borrowed(raw)) else {
                    return false;
                };
                callback(entity)
            })
        }
        let mut context = Some(initialize);
        // SAFETY: the parent, callback and stack context live through this synchronous call.
        let child = unsafe {
            (self.0.registered_child)(
                parent.raw(),
                abi::Vec3(position),
                std::ptr::from_mut(&mut context).cast(),
                call::<F>,
            )
        };
        (child >= 0).then_some(child)
    }
}

pub use abi::LivingFall;
pub type FallAdjustment = fn(&str, LivingFall) -> LivingFall;
static FALL_ADJUSTMENT: OnceLock<FallAdjustment> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct LivingFalls(&'static abi::LivingFallsV1);

pub fn require_living_falls() -> Result<LivingFalls, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::LIVING_FALLS, 1) }.map(LivingFalls)
}

unsafe extern "C" fn adjust_fall(kind: abi::Str, fall: LivingFall) -> LivingFall {
    guard("living fall", fall, || {
        FALL_ADJUSTMENT.get().map_or(fall, |callback| {
            // SAFETY: the host lends the entity id for this call.
            unsafe { callback(kind.str(), fall) }
        })
    })
}

impl LivingFalls {
    /// Adjust fall distance and vertical velocity before living fall damage.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        callback: FallAdjustment,
    ) -> Result<(), RegistrationError> {
        FALL_ADJUSTMENT
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration is live and the trampoline is static.
        RegistrationError::from_code(unsafe { (self.0.register)(registry.reg, adjust_fall) })
    }
}

#[derive(Clone, Copy)]
pub struct DragonFightDrops(&'static abi::DragonFightDropsV1);

pub fn require_dragon_fight_drops() -> Result<DragonFightDrops, InterfaceUnavailable> {
    // SAFETY: this requires the complete v1 table.
    unsafe { crate::require_interface(abi::DRAGON_FIGHT_DROPS, 1) }.map(DragonFightDrops)
}

impl DragonFightDrops {
    /// Drop one item on the specified death tick of a first or repeat dragon fight.
    pub fn add(
        self,
        registry: &mut Registry<'_>,
        tick: u8,
        previously_killed: bool,
        item: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration is live and the host copies the borrowed item id.
        RegistrationError::from_code(unsafe {
            (self.0.add)(registry.reg, tick, previously_killed, s(item))
        })
    }
}

#[derive(Clone, Copy)]
pub struct MobLoot(InterfacePrefix<abi::MobLootV1>);

pub trait MobKill {
    /// Called before the victim's death loot. True selects the empty native table.
    fn on_kill(world: World<'_>, killer: Entity<'_>, victim: Entity<'_>) -> bool;
}

pub fn require_loot() -> Result<MobLoot, InterfaceUnavailable> {
    // SAFETY: the original table ends before select_default; newer fields are size checked.
    unsafe {
        InterfacePrefix::require(
            abi::MOB_LOOT,
            1,
            std::mem::offset_of!(abi::MobLootV1, select_default),
        )
    }
    .map(MobLoot)
}

impl MobLoot {
    pub fn require_pulsed_death_drops(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobLootV1, release_deferred_item))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.release_deferred_item",
                version: 1,
            })
    }

    /// Use the mob's already rolled native loot, not a second roll. During its
    /// own death callback, release one pending stack near the actor with native
    /// drop flags and the specified item velocity. The caller controls cadence.
    pub fn release_deferred_item(
        self,
        mob: Entity<'_>,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, release_deferred_item))
        else {
            return false;
        };
        // SAFETY: the host checks this callback's live mob; both vectors are by value.
        unsafe {
            ((&raw const (*api).release_deferred_item).read())(
                mob.raw(),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        }
    }

    pub fn require_drop_paid_stack(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobLootV1, drop_paid_stack))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.drop_paid_stack",
                version: 1,
            })
    }

    /// Publish one already-funded stack and advance the exact live mob payload
    /// in the same decision. Call from the serial world tick, not inside a
    /// mob goal's shared tick fence. The height is relative to its feet (0..=4).
    pub fn drop_paid_stack(
        self,
        world: World<'_>,
        mob: Entity<'_>,
        uuid: &[u8; 16],
        payload: crate::native_entity::PayloadEdit<'_>,
        stack: &[u8],
        height: f32,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, drop_paid_stack))
        else {
            return false;
        };
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(payload.expected),
            replacement: abi::Str::new(payload.replacement),
        };
        // SAFETY: the field is size checked and all descriptors are callback scoped.
        unsafe {
            ((&raw const (*api).drop_paid_stack).read())(
                world.raw(),
                mob.raw(),
                uuid,
                &raw const payload,
                abi::Str::new(stack),
                height,
            )
        }
    }

    pub fn require_barter(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobLootV1, finish_barter))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.finish_barter",
                version: 1,
            })
    }

    /// Roll a barter table at the mob, consume its held stack and spawn the results.
    /// Call only after the mob has accepted payment and its processing time has elapsed.
    pub fn finish_barter(self, mob: Entity<'_>, table: &str) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, finish_barter))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the mob and table id are borrowed.
        unsafe { ((&raw const (*api).finish_barter).read())(mob.raw(), s(table)) }
    }

    /// Attach a native kill callback to a registered logical mob type.
    pub fn on_kill<M: MobKill>(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn dispatch<M: MobKill>(
            world: abi::WorldRef,
            killer: abi::EntityRef,
            victim: abi::EntityRef,
        ) -> bool {
            guard("native mob kill", false, || {
                match (
                    World::borrowed(world),
                    Entity::borrowed(killer),
                    Entity::borrowed(victim),
                ) {
                    (Some(world), Some(killer), Some(victim)) => M::on_kill(world, killer, victim),
                    _ => false,
                }
            })
        }
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, on_kill))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: registration and the id are live and the dispatch function is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_kill).read())(reg.reg, s(kind), dispatch::<M>)
        })
    }

    pub fn require_deferred_death_drops(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobLootV1, prepare_delayed_items))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.prepare_delayed_items",
                version: 1,
            })
    }

    /// Request native item drops and XP at the end of the death animation.
    /// Call from the initial death callback before native loot is rolled.
    pub fn defer_death_drops(
        self,
        mob: Entity<'_>,
        flags: u8,
        pickup_delay: u8,
        experience: Option<u16>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, defer_death_drops))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the mob is borrowed.
        unsafe {
            ((&raw const (*api).defer_death_drops).read())(
                mob.raw(),
                flags,
                pickup_delay,
                experience.unwrap_or(u16::MAX),
            )
        }
    }

    pub fn require_immediate_death_drop_flags(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::MobLootV1,
                set_immediate_death_drop_flags
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.set_immediate_death_drop_flags",
                version: 1,
            })
    }

    /// Apply glowing and/or finite extended lifetime to this mob's immediate native loot and
    /// equipment drops. Call only from the initial death callback; XP and drop timing stay native.
    /// This setter accepts `death_drop_flags::GLOWING` and `EXTENDED_LIFETIME` only.
    pub fn set_immediate_death_drop_flags(self, mob: Entity<'_>, flags: u8) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::MobLootV1,
            set_immediate_death_drop_flags
        )) else {
            return false;
        };
        // SAFETY: the field is size checked and the mob is borrowed for this callback.
        unsafe { ((&raw const (*api).set_immediate_death_drop_flags).read())(mob.raw(), flags) }
    }

    /// At the final death tick, find the pending items' replaceable publication cell.
    pub fn prepare_delayed_items(self, mob: Entity<'_>) -> Option<abi::Pos> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, prepare_delayed_items))?;
        let mut cell = abi::Pos { x: 0, y: 0, z: 0 };
        // SAFETY: the field is size checked and the mob and cell are borrowed.
        unsafe { ((&raw const (*api).prepare_delayed_items).read())(mob.raw(), &raw mut cell) }
            .then_some(cell)
    }

    /// Suppress the registered mob's death loot table. Saved with the mob.
    pub fn suppress(self, mob: Entity<'_>) -> bool {
        // SAFETY: the mob is borrowed for this callback.
        unsafe { ((&raw const (*self.0.ptr).suppress).read())(mob.raw()) }
    }

    pub fn require_select_default(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobLootV1, select_default))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.select_default",
                version: 1,
            })
    }

    pub fn require_killer_looting_bonus(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobLootV1, killer_looting_bonus))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.killer_looting_bonus",
                version: 1,
            })
    }

    pub fn require_append_death(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobLootV1, append_death))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_loot.append_death",
                version: 1,
            })
    }

    /// Queue a separate native loot roll in the mob's death callback.
    pub fn append_death(self, mob: Entity<'_>, table: &str) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, append_death))
        else {
            return false;
        };
        // SAFETY: field size checked; entity and table are borrowed.
        unsafe { ((&raw const (*api).append_death).read())(mob.raw(), s(table)) }
    }

    /// Add to native Looting when a mob of this kind delivers the killing blow.
    pub fn killer_looting_bonus(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        bonus: u32,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, killer_looting_bonus))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: field size checked and registration and string are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).killer_looting_bonus).read())(reg.reg, s(kind), bonus)
        })
    }

    /// Select a state-dependent native death table before loot drops. Explicit overrides,
    /// suppression and the native loot seed are preserved.
    pub fn select_default(self, mob: Entity<'_>, table: &str) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobLootV1, select_default))
        else {
            return false;
        };
        // SAFETY: field size checked; entity and string borrowed for the callback.
        unsafe { ((&raw const (*api).select_default).read())(mob.raw(), s(table)) }
    }
}

#[derive(Clone, Copy)]
pub struct StructureMobs(InterfacePrefix<abi::StructureMobsV1>);

pub type StructureMobInit = fn(Entity<'_>, &[u8]);

static STRUCTURE_MOB_INIT: OnceLock<StructureMobInit> = OnceLock::new();

pub fn require_structure_mobs() -> Result<StructureMobs, InterfaceUnavailable> {
    // SAFETY: the original published table ends before add_spawn.
    unsafe {
        InterfacePrefix::require(
            abi::STRUCTURE_MOBS,
            1,
            std::mem::offset_of!(abi::StructureMobsV1, add_spawn),
        )
    }
    .map(StructureMobs)
}

unsafe extern "C" fn structure_mob_init(raw: abi::EntityRef, nbt: abi::Str) {
    guard("structure mob initialization", (), || {
        if let (Some(init), Some(mob)) = (STRUCTURE_MOB_INIT.get(), Entity::borrowed(raw)) {
            // SAFETY: the host owns the named-root NBT bytes for this callback.
            init(mob, unsafe { nbt.bytes() });
        }
    });
}

impl StructureMobs {
    pub fn require_natural_spawns(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::StructureMobsV1, add_spawn))
            .map(drop)
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:structure_mobs.add_spawn",
                version: 1,
            })
    }

    /// Add a weighted entry to a natural spawn override for the pieces of matching
    /// structures. `structures` accepts IDs or tags separated by `|` (alternatives)
    /// and `&` (intersection), with optional `!` for exclusions.
    pub fn add_spawn(
        self,
        reg: &mut Registry<'_>,
        spawn: &Spawn<'_>,
        structures: &str,
        rule: SpawnRule,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::StructureMobsV1, add_spawn))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let _ = SPAWN_RULE.set(rule);
        let def = spawn_definition(spawn, structures);
        // SAFETY: the field is size checked and the registration inputs are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_spawn).read())(reg.reg, &raw const def, spawn_rule)
        })
    }

    /// Register initialization for a staged mob type. The callback receives named-root NBT,
    /// up to 64 KiB, from the structure template. The mob has not yet joined the world.
    pub fn on_load(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: StructureMobInit,
    ) -> Result<(), RegistrationError> {
        let installed = STRUCTURE_MOB_INIT.get_or_init(|| callback);
        if !std::ptr::fn_addr_eq(*installed, callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and kind are borrowed for the call. The trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_load).read())(reg.reg, s(kind), structure_mob_init)
        })
    }
}

#[derive(Clone, Copy)]
pub struct MerchantScreen(&'static abi::MerchantScreenV1);

pub struct MerchantAction<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub position: Pos,
    pub incarnation: u64,
    pub offer: Option<usize>,
    pub revision: &'a [u8],
}

pub fn require_merchant_screen() -> Result<MerchantScreen, InterfaceUnavailable> {
    crate::content::require()?;
    // SAFETY: this is the complete v1 merchant screen table.
    unsafe { crate::require_interface(abi::MERCHANT_SCREEN, 1) }.map(MerchantScreen)
}

impl MerchantScreen {
    /// Open a merchant screen backed by exact application-owned trade settlement.
    /// The quote NBT carries the display offers and an opaque revision for the action callback.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        self,
        world: World<'_>,
        player: Entity<'_>,
        pos: Pos,
        incarnation: u64,
        title: &str,
        quotes: &[u8],
        callback: OnMerchantAction,
    ) -> bool {
        if !std::ptr::fn_addr_eq(*MERCHANT_ACTION.get_or_init(|| callback), callback) {
            return false;
        }
        // SAFETY: the host copies the borrowed descriptors before returning.
        unsafe {
            (self.0.open)(&abi::MerchantScreenOpen {
                world: world.raw(),
                player: player.raw(),
                position: pos,
                incarnation,
                title: crate::s(title),
                quotes: abi::Str::new(quotes),
                action: dispatch_merchant_action,
            })
        }
    }
}

pub type OnMerchantAction = fn(MerchantAction<'_>) -> Option<Vec<u8>>;
static MERCHANT_ACTION: OnceLock<OnMerchantAction> = OnceLock::new();

unsafe extern "C" fn dispatch_merchant_action(
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: Pos,
    incarnation: u64,
    offer: i32,
    revision: abi::Str,
    sink: abi::Sink,
) -> bool {
    guard("merchant action", false, || {
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            MERCHANT_ACTION.get(),
        ) else {
            return false;
        };
        let Some(quotes) = callback(MerchantAction {
            world,
            player,
            position,
            incarnation,
            offer: usize::try_from(offer).ok(),
            // SAFETY: the revision is borrowed until this callback returns.
            revision: unsafe { revision.bytes() },
        }) else {
            return false;
        };
        // SAFETY: the sink is borrowed through synchronous dispatch.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&quotes)) };
        true
    })
}

#[derive(Clone, Copy)]
pub struct MobStorage(&'static abi::MobStorageV1);

pub fn require_storage() -> Result<MobStorage, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:mob_storage v1.
    unsafe { crate::require_interface(abi::MOB_STORAGE, 1) }.map(MobStorage)
}

#[derive(Clone, Copy)]
pub struct MobTransfer(&'static abi::MobStorageV1Transfer);

pub fn require_transfer() -> Result<MobTransfer, InterfaceUnavailable> {
    // SAFETY: this is the published extended mob storage table.
    unsafe { crate::require_interface(abi::MOB_STORAGE, 1) }.map(MobTransfer)
}

#[derive(Clone, Copy)]
pub struct MobLookup(&'static abi::MobStorageV1Lookup);

pub fn require_lookup() -> Result<MobLookup, InterfaceUnavailable> {
    // SAFETY: the interface negotiation checks the extended table size.
    unsafe { crate::require_interface(abi::MOB_STORAGE, 1) }.map(MobLookup)
}

#[derive(Clone, Copy)]
pub struct MobClone(&'static abi::MobStorageV1Clone);

pub fn require_clone() -> Result<MobClone, InterfaceUnavailable> {
    // SAFETY: interface negotiation checks the complete appended table size.
    unsafe { crate::require_interface(abi::MOB_STORAGE, 1) }.map(MobClone)
}

impl MobClone {
    /// Copy the snapshot while assigning a new entity UUID, without spawning it.
    pub fn snapshot(
        self,
        kind: &str,
        nbt: &[u8],
        original: [u8; 16],
    ) -> Option<([u8; 16], Vec<u8>)> {
        let mut uuid = [0; 16];
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: all buffers and the sink remain live for this synchronous call.
        unsafe {
            (self.0.clone_snapshot)(s(kind), abi::Str::new(nbt), &original, &raw mut uuid, sink)
        }
        .then_some((uuid, bytes))
    }
}

#[derive(Clone, Copy)]
pub struct DurableMobStorage(&'static abi::MobStorageV2);

pub fn require_durable_storage() -> Result<DurableMobStorage, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:mob_storage v2.
    unsafe { crate::require_interface(abi::MOB_STORAGE, 2) }.map(DurableMobStorage)
}

impl DurableMobStorage {
    /// Report native hostility for a live, storable, unmounted living root.
    pub fn storable_hostile(self, mob: Entity<'_>) -> Option<bool> {
        // SAFETY: the mob is borrowed for this synchronous query.
        match unsafe { (self.0.storable_mob)(mob.raw()) } {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    /// Commit the exact archive edit and queue the saved UUID for publication.
    /// False leaves the supplied archive and the world unchanged.
    pub fn restore_archive(
        self,
        world: World<'_>,
        kind: &str,
        nbt: &[u8],
        at: [f64; 3],
        yaw: f32,
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: world, snapshot and archive inputs are borrowed for the call.
        unsafe {
            (self.0.restore_archive)(
                world.raw(),
                s(kind),
                abi::Str::new(nbt),
                abi::Vec3(at),
                yaw,
                &raw const archive,
            )
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MobLocation {
    /// Save-relative dimension folder. Empty for the root dimension.
    pub dimension: String,
    pub chunk: [i32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MobIdentity {
    Unknown,
    Absent,
    Live(MobLocation),
    Dormant(MobLocation),
}

impl MobLookup {
    /// Locate a saved UUID across the server's dimensions without loading chunks.
    /// This is an observation, not a reservation or a transaction.
    pub fn lookup(self, world: World<'_>, uuid: [u8; 16]) -> MobIdentity {
        let mut chunk = [0; 2];
        let mut dimension = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut dimension).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: UUID, outputs and borrowed world remain live for the call.
        let status = unsafe { (self.0.lookup)(world.raw(), &uuid, &mut chunk, sink) };
        match status {
            0 => MobIdentity::Absent,
            1 | 2 => {
                let Ok(dimension) = String::from_utf8(dimension) else {
                    return MobIdentity::Unknown;
                };
                let location = MobLocation { dimension, chunk };
                if status == 1 {
                    MobIdentity::Live(location)
                } else {
                    MobIdentity::Dormant(location)
                }
            }
            _ => MobIdentity::Unknown,
        }
    }
}

impl MobTransfer {
    pub fn transfer(
        self,
        mob: Entity<'_>,
        destination: World<'_>,
        position: [f64; 3],
    ) -> Option<i32> {
        // SAFETY: both handles are borrowed for this synchronous call.
        let id = unsafe { (self.0.transfer)(mob.raw(), destination.raw(), abi::Vec3(position)) };
        (id >= 0).then_some(id)
    }
}

impl MobStorage {
    pub fn save(self, mob: Entity<'_>) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the borrowed mob and local sink remain live for the call.
        unsafe { (self.0.save)(mob.raw(), sink) }.then_some(bytes)
    }

    pub fn restore(self, world: World<'_>, kind: &str, nbt: &[u8], at: [f64; 3]) -> Option<i32> {
        // SAFETY: the world and input bytes are borrowed for the call.
        let id =
            unsafe { (self.0.restore)(world.raw(), s(kind), abi::Str::new(nbt), abi::Vec3(at)) };
        (id >= 0).then_some(id)
    }
}

#[derive(Clone, Copy)]
pub struct FishBuckets(InterfacePrefix<abi::FishBucketsV1>);

type FishBucketRestored = fn(Entity<'_>);
static FISH_BUCKET_RESTORED: Mutex<BTreeMap<String, FishBucketRestored>> =
    Mutex::new(BTreeMap::new());

unsafe extern "C" fn fish_bucket_restored(raw: abi::EntityRef, key: abi::Str) {
    guard("fish bucket restoration", (), || {
        // SAFETY: the key and entity are borrowed for the callback.
        let key = unsafe { key.str() };
        let callback = FISH_BUCKET_RESTORED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .copied();
        if let (Some(callback), Some(mob)) = (callback, Entity::borrowed(raw)) {
            callback(mob);
        }
    });
}

pub fn require_fish_buckets() -> Result<FishBuckets, InterfaceUnavailable> {
    // SAFETY: the original registration-only prefix is still supported.
    unsafe {
        InterfacePrefix::require(
            abi::FISH_BUCKETS,
            1,
            std::mem::offset_of!(abi::FishBucketsV1, bind_lava),
        )
    }
    .map(FishBuckets)
}

impl FishBuckets {
    pub fn require_preserved_data(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::FishBucketsV1, preserve_data))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:fish_buckets.preserve_data",
                version: 1,
            })
    }

    /// Preserve a named entity data compound through an already bound bucket.
    pub fn preserve_data(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        key: &str,
        restore: FishBucketRestored,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::FishBucketsV1, preserve_data))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut callbacks = FISH_BUCKET_RESTORED
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if callbacks
            .get(key)
            .is_some_and(|callback| !std::ptr::fn_addr_eq(*callback, restore))
        {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the checked table and borrowed registration arguments are live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).preserve_data).read())(
                reg.reg,
                s(item),
                s(key),
                fish_bucket_restored,
            )
        })?;
        callbacks.insert(key.to_owned(), restore);
        Ok(())
    }

    pub fn require_retained_main_hand(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::FishBucketsV1, retain_main_hand))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:fish_buckets.retain_main_hand",
                version: 1,
            })
    }

    /// Preserve the fish's actual native main-hand stack through its bound bucket.
    /// The same item-tag policy applies before capture and before a staged release.
    pub fn retain_main_hand(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        item_tag: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::FishBucketsV1, retain_main_hand))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the checked field and both borrowed identifiers are valid.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).retain_main_hand).read())(reg.reg, s(item), s(item_tag))
        })
    }

    /// Bind a custom cod-bucket item to a registered fish mob. Both must be staged in
    /// the same registration call before binding. Each item and mob can have one binding.
    pub fn bind(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        mob: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and both identifiers are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).bind).read())(reg.reg, s(item), s(mob))
        })
    }

    pub fn require_lava(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::FishBucketsV1, bind_lava))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:fish_buckets.bind_lava",
                version: 1,
            })
    }

    /// Bind a lava-filled mob bucket using native bucketable metadata.
    pub fn bind_lava(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        mob: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::FishBucketsV1, bind_lava))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the checked field and both borrowed identifiers are valid.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).bind_lava).read())(reg.reg, s(item), s(mob))
        })
    }
}

#[derive(Clone, Copy)]
pub struct NativeFishBuckets(&'static abi::FishBucketsV2);

pub fn require_native_fish_buckets() -> Result<NativeFishBuckets, InterfaceUnavailable> {
    // SAFETY: v2 is a separate, complete native binding table.
    unsafe { crate::require_interface(abi::FISH_BUCKETS, 2) }.map(NativeFishBuckets)
}

impl NativeFishBuckets {
    /// Bind a cod-bucket item and a fish to the filled bucket of a staged native fluid.
    pub fn bind_native(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        mob: &str,
        fluid_bucket: &str,
    ) -> Result<(), RegistrationError> {
        let id = s(item);
        // SAFETY: registration and all identifiers are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.bind_native)(reg.reg, &id, 1, s(mob), s(fluid_bucket), abi::Str::EMPTY)
        })
    }

    /// Bind one item per variant. The index is the integer `Variant` in the named entity compound.
    pub fn bind_variants(
        self,
        reg: &mut Registry<'_>,
        items: &[&str],
        mob: &str,
        fluid_bucket: &str,
        variant_key: &str,
    ) -> Result<(), RegistrationError> {
        if !(2..=256).contains(&items.len()) {
            return Err(RegistrationError::InvalidDefinition);
        }
        let ids: Vec<_> = items.iter().map(|item| s(item)).collect();
        // SAFETY: the array and all its identifiers live for the synchronous call.
        RegistrationError::from_code(unsafe {
            (self.0.bind_native)(
                reg.reg,
                ids.as_ptr(),
                ids.len(),
                s(mob),
                s(fluid_bucket),
                s(variant_key),
            )
        })
    }

    /// Set a staged fish species' air ticks in fluid and immediately after bucket release.
    pub fn air_supply(
        self,
        reg: &mut Registry<'_>,
        mob: &str,
        submerged: i16,
        released: i16,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registry and mob id live for the call.
        RegistrationError::from_code(unsafe {
            (self.0.air_supply)(reg.reg, s(mob), submerged, released)
        })
    }
}

#[derive(Clone, Copy)]
pub struct SpawnEggs(InterfacePrefix<abi::SpawnEggsV1>);

pub fn require_spawn_eggs() -> Result<SpawnEggs, InterfaceUnavailable> {
    // SAFETY: the original table ends before spawn; the new field is size checked.
    unsafe {
        InterfacePrefix::require(
            abi::SPAWN_EGGS,
            1,
            std::mem::offset_of!(abi::SpawnEggsV1, spawn),
        )
    }
    .map(SpawnEggs)
}

impl SpawnEggs {
    /// Bind a custom spawn egg to a mob staged in the same registration.
    pub fn bind(
        self,
        reg: &mut Registry<'_>,
        item: &str,
        mob: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and both identifiers are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).bind).read())(reg.reg, s(item), s(mob))
        })
    }

    /// Require runtime spawning during startup when a mod depends on it.
    pub fn require_spawn(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::SpawnEggsV1, spawn))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:spawn_eggs.spawn",
                version: 1,
            })
    }

    /// Spawn one creature at a loaded block using the exact saved stack.
    /// Only a successful spawn returns true; the caller owns any item debit.
    pub fn spawn(self, world: World<'_>, pos: abi::Pos, stack: &[u8]) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::SpawnEggsV1, spawn)) else {
            return false;
        };
        // SAFETY: the field exists and the world and bytes are borrowed for this call.
        unsafe { ((&raw const (*api).spawn).read())(world.raw(), pos, abi::Str::new(stack)) }
    }
}

#[derive(Clone, Copy)]
pub struct MobHealth(InterfacePrefix<abi::MobHealthV1>);

#[derive(Clone, Copy)]
pub struct AttributeModifiers(&'static abi::AttributeModifiersV1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum AttributeOperation {
    AddValue = abi::ATTRIBUTE_ADD_VALUE,
    AddMultipliedBase = abi::ATTRIBUTE_ADD_MULTIPLIED_BASE,
    AddMultipliedTotal = abi::ATTRIBUTE_ADD_MULTIPLIED_TOTAL,
}

pub fn require_attribute_modifiers() -> Result<AttributeModifiers, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:attribute_modifiers v1.
    unsafe { crate::require_interface(abi::ATTRIBUTE_MODIFIERS, 1) }.map(AttributeModifiers)
}

impl AttributeModifiers {
    /// Add or replace a modifier by its namespaced id without changing the base.
    /// Permanent modifiers are saved with the entity; transient ones are not.
    pub fn set(
        self,
        entity: Entity<'_>,
        attribute: &str,
        id: &str,
        amount: f64,
        operation: AttributeOperation,
        permanent: bool,
    ) -> bool {
        // SAFETY: all handles and strings are borrowed for this call.
        unsafe {
            (self.0.set)(
                entity.raw(),
                s(attribute),
                s(id),
                amount,
                operation as u8,
                permanent,
            )
        }
    }

    pub fn remove(self, entity: Entity<'_>, attribute: &str, id: &str) -> bool {
        // SAFETY: all handles and strings are borrowed for this call.
        unsafe { (self.0.remove)(entity.raw(), s(attribute), s(id)) }
    }
}

pub fn require_health() -> Result<MobHealth, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:mob_health v1.
    unsafe {
        InterfacePrefix::require(
            abi::MOB_HEALTH,
            1,
            std::mem::offset_of!(abi::MobHealthV1, set_attribute_base),
        )
    }
    .map(MobHealth)
}

impl MobHealth {
    pub fn require_attributes(self) -> Result<(), InterfaceUnavailable> {
        if self
            .0
            .upto(std::mem::offset_of!(abi::MobHealthV1, set_attribute_base))
            .is_none()
        {
            return Err(InterfaceUnavailable {
                name: "moddedmc:mob_health.set_attribute_base",
                version: 1,
            });
        }
        Ok(())
    }

    pub fn require_death_animation(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::MobHealthV1,
                set_death_animation_ticks
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_health.set_death_animation_ticks",
                version: 1,
            })
    }

    /// Delay removal of a dying mob until its released death animation ends.
    pub fn set_death_animation_ticks(self, mob: Entity<'_>, ticks: u8) -> bool {
        self.require_death_animation().is_ok()
            // SAFETY: the appended field exists and the entity is borrowed for this call.
            && unsafe {
                ((&raw const (*self.0.ptr).set_death_animation_ticks).read())(mob.raw(), ticks)
            }
    }

    pub fn set_attribute(self, mob: Entity<'_>, name: &str, value: f64) -> bool {
        // SAFETY: the table size is checked and the entity and identifier are borrowed.
        self.require_attributes().is_ok()
            && unsafe {
                ((&raw const (*self.0.ptr).set_attribute_base).read())(mob.raw(), s(name), value)
            }
    }

    /// Set a registered mob's health directly, with no attack or heal event.
    pub fn set(self, mob: Entity<'_>, health: f32) -> bool {
        // SAFETY: the entity is borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).set_health).read())(mob.raw(), health) }
    }
}

#[derive(Clone, Copy)]
pub struct Mobs(InterfacePrefix<abi::MobsV1>);

/// A mob type to register.
pub struct Mob<'a> {
    pub id: &'a str,
    /// The vanilla mob that carries it, such as `minecraft:ravager`.
    pub carrier: &'a str,
    /// Base attribute values, such as `("minecraft:max_health", 40.0)`.
    pub attributes: &'a [(&'a str, f64)],
}

/// Calls appended to `moddedmc:mobs` v1 after its first release.
#[derive(Clone, Copy)]
pub enum MobsExtension {
    /// Death, UUIDs, health, passengers, gravity, fire, the hurt cooldown and the player calls
    /// taming and riding need.
    Taming,
    /// `add_spawn`: biome spawn pool entries.
    NaturalSpawns,
    /// `Mobs::open_trades`.
    Trading,
    /// `Mobs::award_advancement`.
    Advancements,
    /// Game-time combat history in both directions.
    CombatHistory,
    /// Merchant screen closure callbacks.
    MerchantClose,
    /// Ownership, alliances and custom rider attachment/dismount positions.
    PetsSeats,
    /// Validated, transient companion rig bone positions.
    RigBones,
    RaidContext,
    /// Native swept custom projectile movement and direct/causing damage sources.
    ControlledProjectiles,
    ProjectileImpacts,
    EffectProjectiles,
    BeamWires,
    MultipartRegions,
    SuccessfulSpawns,
    TradeRestock,
    MovementCollision,
    ControlledProjectileHit,
    AgeAndBreeding,
    /// Native villager profession, offer generation, career advancement and cycling.
    VillagerMerchant,
    VillagerSavedMerchant,
    LogicalBreeding,
    EggLaying,
    OffspringInitialization,
    ControlledProjectileContact,
    ControlledProjectileMargin,
    ControlledProjectileBlockCallback,
    ControlledProjectileBlockPermission,
    PreviousProjectileHit,
    EffectProjectileContact,
    ProjectileImpactActions,
    DeathTicks,
    RidingJump,
    GroundSideDismount,
    JournaledDeathDrops,
    /// Atomic durable replacement of mob state and a registered archive.
    JournaledState,
    BedSleep,
    VillagerWork,
    CriterionTriggers,
    DeathSource,
    CustomStatistics,
    AdvancementCompletion,
    ConversionSpawn,
    CarrierBreeding,
    StableSeats,
    TameStatus,
    SpawnContext,
    RaiderPatrol,
    VillageProximity,
    VillagerBrain,
    RaidEnvironment,
    RaiderPatrolState,
    WorkstationProfession,
    CurrentVillagerOffers,
    SpawnPoolWeight,
    RememberAttacker,
    TravelRelationships,
    /// Native stateless falling blocks, including lazy presentation-only content.
    FallingBlockPreflight,
    BiomeSpawner,
    /// Reversible native persistence (the saved PersistenceRequired flag).
    Persistence,
    /// Consume a real native Snowball collision as a zero thrown contact.
    ZeroThrownSnowballContact,
}

/// A native villager's remembered point of interest.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VillagerPoi {
    Home = abi::villager_poi_kind::HOME,
    JobSite = abi::villager_poi_kind::JOB_SITE,
    MeetingPoint = abi::villager_poi_kind::MEETING_POINT,
}

/// Vanilla base class whose tame flag should be read.
#[repr(u8)]
#[derive(Clone, Copy)]
pub enum TameFamily {
    AbstractHorse = abi::tame_family::ABSTRACT_HORSE,
    TamableAnimal = abi::tame_family::TAMABLE_ANIMAL,
}

pub type AdvancementCompletedHandler = fn(World<'_>, Entity<'_>, &str);
static ADVANCEMENT_COMPLETED: OnceLock<AdvancementCompletedHandler> = OnceLock::new();

unsafe extern "C" fn advancement_completed(
    world: abi::WorldRef,
    player: abi::EntityRef,
    id: abi::Str,
) {
    guard("advancement completed", (), || {
        if let (Some(callback), Some(world), Some(player)) = (
            ADVANCEMENT_COMPLETED.get(),
            World::borrowed(world),
            Entity::borrowed(player),
        ) {
            // SAFETY: the host borrows the identifier for the callback.
            callback(world, player, unsafe { id.str() });
        }
    });
}

pub type VillagerWorkHandler = fn(World<'_>, Entity<'_>, bool);
static VILLAGER_WORK: OnceLock<VillagerWorkHandler> = OnceLock::new();

unsafe extern "C" fn villager_work(
    world: abi::WorldRef,
    villager: abi::EntityRef,
    restocked: bool,
) {
    guard("villager work", (), || {
        if let (Some(callback), Some(world), Some(villager)) = (
            VILLAGER_WORK.get(),
            World::borrowed(world),
            Entity::borrowed(villager),
        ) {
            callback(world, villager, restocked);
        }
    });
}

/// The killing blow, available only within the mob's death callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeathSource {
    pub damage_type: String,
    pub direct: Option<i32>,
    pub causing: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProjectileStep {
    Miss([f64; 3]),
    Block([f64; 3]),
    Entity([f64; 3]),
}

/// Exact collision of a controlled projectile with a block or entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EffectProjectileContact {
    Miss([f64; 3]),
    Block {
        position: [f64; 3],
        block_face: Option<(abi::Pos, u8)>,
    },
    Entity {
        position: [f64; 3],
        target: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProjectileContact {
    Miss([f64; 3]),
    Block {
        position: [f64; 3],
        /// None for the world border.
        block: Option<abi::Pos>,
    },
    Entity {
        position: [f64; 3],
        target: i32,
        region: Option<usize>,
        multiplier: f32,
    },
}

/// Borrowed collision information before native impact effects run.
pub struct ProjectileImpact<'a> {
    pub world: World<'a>,
    pub projectile: Entity<'a>,
    pub target: Option<Entity<'a>>,
    pub block: Option<abi::Pos>,
    pub position: [f64; 3],
    pub world_border: bool,
}
impl ProjectileImpact<'_> {
    /// Replace this actual native Snowball entity impact with its zero-damage
    /// thrown reaction and retire the carrier. The host uses only its observed
    /// direct projectile, target, impact point, region and optional native owner.
    /// Some(false) is a real rejected hit, not unavailable. Both Some outcomes
    /// have retired the same projectile; native default impact is suppressed.
    /// Other impacts, stale handles and repeat calls return None.
    pub fn consume_zero_thrown_snowball_contact(&self) -> Option<bool> {
        let api = require().ok()?.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            consume_zero_thrown_snowball_contact
        ))?;
        // SAFETY: the native dispatcher lends this exact projectile for the call.
        match unsafe {
            ((&raw const (*api).consume_zero_thrown_snowball_contact).read())(
                self.projectile.raw(),
            )
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

pub type ProjectileImpactHandler = fn(ProjectileImpact<'_>) -> bool;
static PROJECTILE_IMPACT: OnceLock<ProjectileImpactHandler> = OnceLock::new();

unsafe extern "C" fn projectile_impact(
    world: abi::WorldRef,
    projectile: abi::EntityRef,
    target: abi::EntityRef,
    block: *const abi::Pos,
    position: abi::Vec3,
    world_border: bool,
) -> bool {
    guard("projectile impact", false, || {
        let (Some(handler), Some(world), Some(projectile)) = (
            PROJECTILE_IMPACT.get(),
            World::borrowed(world),
            Entity::borrowed(projectile),
        ) else {
            return false;
        };
        handler(ProjectileImpact {
            world,
            projectile,
            target: Entity::borrowed(target),
            // SAFETY: optional position is borrowed for the synchronous callback.
            block: unsafe { block.as_ref() }.copied(),
            position: position.0,
            world_border,
        })
    })
}

/// Where a spawn entry's mob can appear (vanilla `SpawnPlacementTypes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnLocation {
    Unrestricted,
    OnGround,
    InWater,
    InLava,
    /// Apply ordinary ON_GROUND restrictions without carrier block affinities and immunities.
    OnGroundDefaultMob,
}

/// A vanilla `MobCategory`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnCategory {
    Monster,
    Creature,
    Ambient,
    Axolotls,
    UndergroundWaterCreature,
    WaterCreature,
    WaterAmbient,
}

impl SpawnCategory {
    const fn name(self) -> &'static str {
        match self {
            Self::Monster => "monster",
            Self::Creature => "creature",
            Self::Ambient => "ambient",
            Self::Axolotls => "axolotls",
            Self::UndergroundWaterCreature => "underground_water_creature",
            Self::WaterCreature => "water_creature",
            Self::WaterAmbient => "water_ambient",
        }
    }
}

/// An owned row inspected from the live native biome pool, without spawning.
#[derive(Clone, Debug, PartialEq)]
pub struct BiomeSpawnEntry {
    pub kind: String,
    pub weight: i32,
    pub minimum: i32,
    pub maximum: i32,
    pub dimensions: [f32; 2],
}

unsafe extern "C" fn collect_biome_spawn_entry(
    list: *mut std::ffi::c_void,
    entry: *const abi::BiomeSpawnEntry,
) {
    // SAFETY: the host invokes our callback synchronously with a valid row.
    let (list, entry) = unsafe { (&mut *list.cast::<Vec<BiomeSpawnEntry>>(), &*entry) };
    // SAFETY: the kind is borrowed from the host only through this callback.
    let kind = unsafe { entry.kind.str() }.to_owned();
    list.push(BiomeSpawnEntry {
        kind,
        weight: entry.weight,
        minimum: entry.minimum,
        maximum: entry.maximum,
        dimensions: entry.dimensions,
    });
}

/// A biome spawn pool entry for a mob type this mod registered.
pub struct Spawn<'a, Category = SpawnCategory> {
    pub kind: &'a str,
    /// A biome id or `#tag`. Hosts supporting biome expressions also accept
    /// alternatives separated by `|`, intersections by `&`, and excluded terms
    /// prefixed by `!`.
    pub biomes: &'a str,
    pub category: Category,
    pub weight: i32,
    pub min_count: i32,
    pub max_count: i32,
    pub location: SpawnLocation,
    /// Also apply the carrier's vanilla spawn rules before the mod's check.
    pub carrier_rules: bool,
}

pub use abi::NamedSpawnPackLimits;

/// An owned namespace's distinct native spawn population, with no carrier cap substitution.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NamedSpawnCategory<'a> {
    pub id: &'a str,
    pub cap: i32,
    pub despawn_distance: i32,
    pub friendly: bool,
    pub persistent: bool,
}

#[derive(Clone, Copy)]
pub struct NamedNaturalSpawns(InterfacePrefix<abi::NamedNaturalSpawnsV1>);

pub fn require_named_natural_spawns() -> Result<NamedNaturalSpawns, InterfaceUnavailable> {
    // SAFETY: requires the complete first version including add.
    unsafe {
        InterfacePrefix::require(
            abi::NAMED_NATURAL_SPAWNS,
            1,
            std::mem::size_of::<abi::NamedNaturalSpawnsV1>(),
        )
    }
    .map(NamedNaturalSpawns)
}

impl NamedNaturalSpawns {
    /// The same category id must specify identical policy on each entry. Each mob's
    /// entries must use that one category so live and cold cap accounting agree.
    pub fn add(
        self,
        reg: &mut Registry<'_>,
        spawn: &Spawn<'_, NamedSpawnCategory<'_>>,
        pack: NamedSpawnPackLimits,
        rule: SpawnRule,
    ) -> Result<(), RegistrationError> {
        let _ = SPAWN_RULE.set(rule);
        let category = spawn.category;
        let def = spawn_definition_with_name(spawn, spawn.biomes, category.id);
        let policy = abi::NamedSpawnCategoryPolicy {
            cap: category.cap,
            despawn_distance: category.despawn_distance,
            friendly: category.friendly,
            persistent: category.persistent,
        };
        // SAFETY: all fields are size checked and the registration and strings are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add).read())(
                reg.reg,
                &raw const def,
                policy,
                pack,
                spawn_rule,
            )
        })
    }
}

/// A position the spawner is trying.
pub struct SpawnCheck<'a> {
    pub kind: &'a str,
    pub position: crate::Pos,
    pub biome: &'a str,
    /// Summed weight of the vanilla entries in the same category's pool there.
    pub vanilla_weight: i32,
    pub chunk_generation: bool,
}

/// A mod mob's spawn rule. One per mod: the first one passed serves every spawn.
pub type SpawnRule = fn(world: World<'_>, spawn: &SpawnCheck<'_>) -> bool;

static SPAWN_RULE: OnceLock<SpawnRule> = OnceLock::new();

/// Successful natural spawn; return true to mark the group claimed.
pub type SpawnedHandler = fn(World<'_>, Entity<'_>, u8, u64, bool) -> bool;
static SPAWNED: Mutex<BTreeMap<String, SpawnedHandler>> = Mutex::new(BTreeMap::new());

pub type SpawnContextHandler = fn(World<'_>, Entity<'_>, u32, crate::equipment::SpawnRandom<'_>);
static SPAWN_CONTEXT: Mutex<BTreeMap<String, SpawnContextHandler>> = Mutex::new(BTreeMap::new());

unsafe extern "C" fn spawn_context(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    reason: u32,
    mut random: abi::SpawnRandom,
) {
    guard("logical mob spawn", (), || {
        let (Some(world), Some(mob)) = (World::borrowed(world), Entity::borrowed(mob)) else {
            return;
        };
        let Some(kind) = require().ok().and_then(|api| api.kind(mob)) else {
            return;
        };
        let handler = SPAWN_CONTEXT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(kind)
            .copied();
        if let Some(handler) = handler {
            handler(
                world,
                mob,
                reason,
                crate::equipment::SpawnRandom(&mut random),
            );
        }
    });
}

pub type BredHandler = fn(World<'_>, Entity<'_>, Entity<'_>, Entity<'_>);
static BRED: Mutex<BTreeMap<String, BredHandler>> = Mutex::new(BTreeMap::new());

unsafe extern "C" fn bred(
    world: abi::WorldRef,
    parent: abi::EntityRef,
    mate: abi::EntityRef,
    baby: abi::EntityRef,
) {
    guard("offspring initialization", (), || {
        let (Some(world), Some(parent), Some(mate), Some(baby)) = (
            World::borrowed(world),
            Entity::borrowed(parent),
            Entity::borrowed(mate),
            Entity::borrowed(baby),
        ) else {
            return;
        };
        let Some(kind) = require().ok().and_then(|mobs| mobs.kind(baby)) else {
            return;
        };
        let handler = BRED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(kind)
            .copied();
        if let Some(handler) = handler {
            handler(world, parent, mate, baby);
        }
    });
}

unsafe extern "C" fn spawned(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    reason: u8,
    group: u64,
    claimed: bool,
) -> bool {
    guard("successful spawn", false, || {
        let (Some(world), Some(mob)) = (World::borrowed(world), Entity::borrowed(mob)) else {
            return false;
        };
        let Some(kind) = require().ok().and_then(|mobs| mobs.kind(mob)) else {
            return false;
        };
        let handler = SPAWNED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(kind)
            .copied();
        handler.is_some_and(|handler| handler(world, mob, reason, group, claimed))
    })
}

unsafe extern "C" fn spawn_rule(world: abi::WorldRef, check: *const abi::SpawnCheck) -> bool {
    guard("spawn rule", false, || {
        // SAFETY: the host passes a live check for this call.
        let (Some(rule), Some(world), Some(check)) =
            (SPAWN_RULE.get(), World::borrowed(world), unsafe {
                check.as_ref()
            })
        else {
            return false;
        };
        // SAFETY: the check's strings are live for the call.
        let (kind, biome) = unsafe { (check.kind.str(), check.biome.str()) };
        rule(
            world,
            &SpawnCheck {
                kind,
                position: check.position,
                biome,
                vanilla_weight: check.vanilla_weight,
                chunk_generation: check.chunk_generation,
            },
        )
    })
}

/// Hears a mod mob die, before its loot drops.
pub type DeathHandler = fn(world: World<'_>, mob: Entity<'_>);
pub type DeathTickHandler = fn(World<'_>, Entity<'_>, u8);
/// Pure planner for the mod-owned inventory in the complete saved mob record.
pub type DeathDropsHandler = fn(&[u8]) -> Option<Vec<Vec<u8>>>;
static DEATH_DROPS: Mutex<Option<BTreeMap<String, DeathDropsHandler>>> = Mutex::new(None);

unsafe extern "C" fn death_drops(kind: abi::Str, record: abi::Str, out: abi::Sink) -> bool {
    guard("journaled mob death drops", false, || {
        // SAFETY: the host borrows the kind and record for this synchronous call.
        let (kind, record) = unsafe { (kind.str(), record.bytes()) };
        let handler = DEATH_DROPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|handlers| handlers.get(kind).copied());
        let Some(stacks) = handler.and_then(|handler| handler(record)) else {
            return false;
        };
        if stacks.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        for (index, stack) in stacks.iter().enumerate() {
            // SAFETY: the sink copies each stack before returning.
            unsafe { (out.put)(out.ctx, index as u64, abi::Str::new(stack)) };
        }
        true
    })
}
static DEATH_TICKS: Mutex<BTreeMap<String, DeathTickHandler>> = Mutex::new(BTreeMap::new());

unsafe extern "C" fn death_tick(world: abi::WorldRef, mob: abi::EntityRef, tick: u8) {
    guard("mob death tick", (), || {
        let (Some(world), Some(mob)) = (World::borrowed(world), Entity::borrowed(mob)) else {
            return;
        };
        let Some(kind) = require().ok().and_then(|mobs| mobs.kind(mob)) else {
            return;
        };
        let handler = DEATH_TICKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(kind)
            .copied();
        if let Some(handler) = handler {
            handler(world, mob, tick);
        }
    });
}

pub type MerchantCloseHandler = fn(World<'_>, Entity<'_>, Entity<'_>);
static MERCHANT_CLOSE: Mutex<BTreeMap<String, MerchantCloseHandler>> = Mutex::new(BTreeMap::new());

unsafe extern "C" fn merchant_close(
    world: abi::WorldRef,
    player: abi::EntityRef,
    merchant: abi::EntityRef,
) {
    guard("merchant close", (), || {
        let (Some(world), Some(player), Some(merchant)) = (
            World::borrowed(world),
            Entity::borrowed(player),
            Entity::borrowed(merchant),
        ) else {
            return;
        };
        let Some(kind) = require().ok().and_then(|mobs| mobs.kind(merchant)) else {
            return;
        };
        let handler = MERCHANT_CLOSE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(kind)
            .copied();
        if let Some(handler) = handler {
            handler(world, player, merchant);
        }
    });
}

// Death callbacks are per *mob kind*, not per dynamic library. A single mod
// can register different death behaviors (e.g. Spiky Bug versus Ambusher).
static DEATH: Mutex<Option<BTreeMap<String, DeathHandler>>> = Mutex::new(None);

fn death_callbacks() -> std::sync::MutexGuard<'static, Option<BTreeMap<String, DeathHandler>>> {
    DEATH.lock().unwrap_or_else(PoisonError::into_inner)
}

fn death_handler(kind: &str) -> Option<DeathHandler> {
    death_callbacks().as_ref()?.get(kind).copied()
}

pub fn require() -> Result<Mobs, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:mobs v1; appended fields are read
    // only after require_extension checks the size.
    unsafe { InterfacePrefix::require(abi::MOBS, 1, abi::MOBS_V1_BASE_SIZE) }.map(Mobs)
}

fn spawn_definition(spawn: &Spawn<'_>, scope: &str) -> abi::SpawnDefinition {
    spawn_definition_with_name(spawn, scope, spawn.category.name())
}

fn spawn_definition_with_name<Category>(
    spawn: &Spawn<'_, Category>,
    scope: &str,
    category: &str,
) -> abi::SpawnDefinition {
    abi::SpawnDefinition {
        kind: s(spawn.kind),
        biomes: s(scope),
        category: s(category),
        weight: spawn.weight,
        min_count: spawn.min_count,
        max_count: spawn.max_count,
        location: match spawn.location {
            SpawnLocation::Unrestricted => abi::spawn_location::UNRESTRICTED,
            SpawnLocation::OnGround => abi::spawn_location::ON_GROUND,
            SpawnLocation::OnGroundDefaultMob => abi::spawn_location::ON_GROUND_DEFAULT_MOB,
            SpawnLocation::InWater => abi::spawn_location::IN_WATER,
            SpawnLocation::InLava => abi::spawn_location::IN_LAVA,
        },
        carrier_rules: spawn.carrier_rules,
    }
}

unsafe extern "C" fn death(world: abi::WorldRef, mob: abi::EntityRef) {
    guard("mob death", (), || {
        let (Some(world), Some(mob)) = (World::borrowed(world), Entity::borrowed(mob)) else {
            return;
        };
        let kind = if mob.as_player().is_some() {
            Some("minecraft:player")
        } else {
            require().ok().and_then(|mobs| mobs.kind(mob))
        };
        if let Some(handler) = kind.and_then(death_handler) {
            handler(world, mob);
        }
    });
}

impl Mobs {
    pub fn require_extension(self, extension: MobsExtension) -> Result<(), InterfaceUnavailable> {
        let (end, name) = match extension {
            MobsExtension::Taming => (
                std::mem::offset_of!(abi::MobsV1, make_persistent),
                "moddedmc:mobs.taming",
            ),
            MobsExtension::NaturalSpawns => (
                std::mem::offset_of!(abi::MobsV1, add_spawn),
                "moddedmc:mobs.natural_spawns",
            ),
            MobsExtension::Trading => (
                std::mem::offset_of!(abi::MobsV1, open_trades),
                "moddedmc:mobs.trading",
            ),
            MobsExtension::Advancements => (
                std::mem::offset_of!(abi::MobsV1, award_advancement),
                "moddedmc:mobs.advancements",
            ),
            MobsExtension::CombatHistory => (
                std::mem::offset_of!(abi::MobsV1, last_hurt_by_mob),
                "moddedmc:mobs.combat_history",
            ),
            MobsExtension::MerchantClose => (
                std::mem::offset_of!(abi::MobsV1, on_merchant_close),
                "moddedmc:mobs.merchant_close",
            ),
            MobsExtension::PetsSeats => (
                std::mem::offset_of!(abi::MobsV1, set_dismount_offsets),
                "moddedmc:mobs.pets_seats",
            ),
            MobsExtension::RigBones => (
                std::mem::offset_of!(abi::MobsV1, rig_bone_position),
                "moddedmc:mobs.rig_bones",
            ),
            MobsExtension::RaidContext => (
                std::mem::offset_of!(abi::MobsV1, raid_member),
                "moddedmc:mobs.raid_context",
            ),
            MobsExtension::ControlledProjectiles => (
                std::mem::offset_of!(abi::MobsV1, hurt_from),
                "moddedmc:mobs.controlled_projectiles",
            ),
            MobsExtension::ProjectileImpacts => (
                std::mem::offset_of!(abi::MobsV1, on_projectile_impact),
                "moddedmc:mobs.projectile_impacts",
            ),
            MobsExtension::EffectProjectiles => (
                std::mem::offset_of!(abi::MobsV1, step_effect_projectile),
                "moddedmc:mobs.effect_projectiles",
            ),
            MobsExtension::BeamWires => (
                std::mem::offset_of!(abi::MobsV1, power_beam_wires),
                "moddedmc:mobs.beam_wires",
            ),
            MobsExtension::MultipartRegions => (
                std::mem::offset_of!(abi::MobsV1, set_multipart_regions),
                "moddedmc:mobs.multipart_regions",
            ),
            MobsExtension::SuccessfulSpawns => (
                std::mem::offset_of!(abi::MobsV1, on_spawned),
                "moddedmc:mobs.successful_spawns",
            ),
            MobsExtension::TradeRestock => (
                std::mem::offset_of!(abi::MobsV1, replace_trade_offers),
                "moddedmc:mobs.trade_restock",
            ),
            MobsExtension::MovementCollision => (
                std::mem::offset_of!(abi::MobsV1, movement_collided),
                "moddedmc:mobs.movement_collision",
            ),
            MobsExtension::ControlledProjectileHit => (
                std::mem::offset_of!(abi::MobsV1, step_controlled_projectile_hit),
                "moddedmc:mobs.controlled_projectile_hit",
            ),
            MobsExtension::AgeAndBreeding => (
                std::mem::offset_of!(abi::MobsV1, is_breeding_food),
                "moddedmc:mobs.age_and_breeding",
            ),
            MobsExtension::VillagerMerchant => (
                std::mem::offset_of!(abi::MobsV1, villager_cycle_offers),
                "moddedmc:mobs.villager_merchant",
            ),
            MobsExtension::VillagerSavedMerchant => (
                std::mem::offset_of!(abi::MobsV1, villager_saved_update),
                "moddedmc:mobs.villager_saved_merchant",
            ),
            MobsExtension::LogicalBreeding => (
                std::mem::offset_of!(abi::MobsV1, feed_breeding),
                "moddedmc:mobs.logical_breeding",
            ),
            MobsExtension::EggLaying => (
                std::mem::offset_of!(abi::MobsV1, set_egg_lay_table),
                "moddedmc:mobs.egg_laying",
            ),
            MobsExtension::OffspringInitialization => (
                std::mem::offset_of!(abi::MobsV1, on_bred),
                "moddedmc:mobs.offspring_initialization",
            ),
            MobsExtension::ProjectileImpactActions => (
                std::mem::offset_of!(abi::MobsV1, spawn_falling_block),
                "moddedmc:mobs.projectile_impact_actions",
            ),
            MobsExtension::EffectProjectileContact => (
                std::mem::offset_of!(abi::MobsV1, step_effect_projectile_contact),
                "moddedmc:mobs.effect_projectile_contact",
            ),
            MobsExtension::ControlledProjectileContact => (
                std::mem::offset_of!(abi::MobsV1, step_controlled_projectile_contact),
                "moddedmc:mobs.controlled_projectile_contact",
            ),
            MobsExtension::ControlledProjectileMargin => (
                std::mem::offset_of!(abi::MobsV1, step_controlled_projectile_with_margin),
                "moddedmc:mobs.controlled_projectile_margin",
            ),
            MobsExtension::ControlledProjectileBlockCallback => (
                std::mem::offset_of!(abi::MobsV1, controlled_projectile_block_callback),
                "moddedmc:mobs.controlled_projectile_block_callback",
            ),
            MobsExtension::PreviousProjectileHit => (
                std::mem::offset_of!(abi::MobsV1, previous_projectile_hit),
                "moddedmc:mobs.previous_projectile_hit",
            ),
            MobsExtension::ControlledProjectileBlockPermission => (
                std::mem::offset_of!(abi::MobsV1, controlled_projectile_may_interact),
                "moddedmc:mobs.controlled_projectile_may_interact",
            ),
            MobsExtension::DeathTicks => (
                std::mem::offset_of!(abi::MobsV1, on_death_tick),
                "moddedmc:mobs.death_ticks",
            ),
            MobsExtension::RidingJump => (
                std::mem::offset_of!(abi::MobsV1, take_riding_jump),
                "moddedmc:mobs.riding_jump",
            ),
            MobsExtension::GroundSideDismount => (
                std::mem::offset_of!(abi::MobsV1, set_ground_side_dismount),
                "moddedmc:mobs.ground_side_dismount",
            ),
            MobsExtension::JournaledDeathDrops => (
                std::mem::offset_of!(abi::MobsV1, on_death_drops_journaled),
                "moddedmc:mobs.on_death_drops_journaled",
            ),
            MobsExtension::JournaledState => (
                std::mem::offset_of!(abi::MobsV1, compare_state_archive),
                "moddedmc:mobs.compare_state_archive",
            ),
            MobsExtension::BedSleep => (
                std::mem::offset_of!(abi::MobsV1, mob_sleeping),
                "moddedmc:mobs.bed_sleep",
            ),
            MobsExtension::VillagerWork => (
                std::mem::offset_of!(abi::MobsV1, on_villager_work),
                "moddedmc:mobs.villager_work",
            ),
            MobsExtension::CriterionTriggers => (
                std::mem::offset_of!(abi::MobsV1, fire_criterion_trigger),
                "moddedmc:mobs.criterion_triggers",
            ),
            MobsExtension::DeathSource => (
                std::mem::offset_of!(abi::MobsV1, death_source),
                "moddedmc:mobs.death_source",
            ),
            MobsExtension::CustomStatistics => (
                std::mem::offset_of!(abi::MobsV1, increment_custom_stat),
                "moddedmc:mobs.custom_statistics",
            ),
            MobsExtension::AdvancementCompletion => (
                std::mem::offset_of!(abi::MobsV1, on_advancement_completed),
                "moddedmc:mobs.advancement_completion",
            ),
            MobsExtension::ConversionSpawn => (
                std::mem::offset_of!(abi::MobsV1, spawn_conversion),
                "moddedmc:mobs.spawn_conversion",
            ),
            MobsExtension::CarrierBreeding => (
                std::mem::offset_of!(abi::MobsV1, add_carrier_breeding_goal),
                "moddedmc:mobs.carrier_breeding",
            ),
            MobsExtension::StableSeats => (
                std::mem::offset_of!(abi::MobsV1, mob_clicked_hit),
                "moddedmc:mobs.stable_seats",
            ),
            MobsExtension::TameStatus => (
                std::mem::offset_of!(abi::MobsV1, tame_status),
                "moddedmc:mobs.tame_status",
            ),
            MobsExtension::CurrentVillagerOffers => (
                std::mem::offset_of!(abi::MobsV1, cycle_current_villager_offers),
                "moddedmc:mobs.cycle_current_villager_offers",
            ),
            MobsExtension::WorkstationProfession => (
                std::mem::offset_of!(abi::MobsV1, workstation_profession),
                "moddedmc:mobs.workstation_profession",
            ),
            MobsExtension::RaiderPatrol => (
                std::mem::offset_of!(abi::MobsV1, raid_wave_leader),
                "moddedmc:mobs.raider_patrol",
            ),
            MobsExtension::VillageProximity => (
                std::mem::offset_of!(abi::MobsV1, close_to_village),
                "moddedmc:mobs.village_proximity",
            ),
            MobsExtension::VillagerBrain => (
                std::mem::offset_of!(abi::MobsV1, set_villager_alarm),
                "moddedmc:mobs.villager_brain",
            ),
            MobsExtension::RaidEnvironment => (
                std::mem::offset_of!(abi::MobsV1, raid_environment_allows_start),
                "moddedmc:mobs.raid_environment",
            ),
            MobsExtension::RaiderPatrolState => (
                std::mem::offset_of!(abi::MobsV1, configure_raider_patrol_state),
                "moddedmc:mobs.raider_patrol_state",
            ),
            MobsExtension::SpawnPoolWeight => (
                std::mem::offset_of!(abi::MobsV1, spawn_pool_weight),
                "moddedmc:mobs.spawn_pool_weight",
            ),
            MobsExtension::SpawnContext => (
                std::mem::offset_of!(abi::MobsV1, spawn_with_reason),
                "moddedmc:mobs.spawn_context",
            ),
            MobsExtension::RememberAttacker => (
                std::mem::offset_of!(abi::MobsV1, remember_attacker),
                "moddedmc:mobs.remember_attacker",
            ),
            MobsExtension::TravelRelationships => (
                std::mem::offset_of!(abi::MobsV1, controlling_passenger),
                "moddedmc:mobs.travel_relationships",
            ),
            MobsExtension::FallingBlockPreflight => (
                std::mem::offset_of!(abi::MobsV1, can_spawn_falling_block),
                "moddedmc:mobs.falling_block_preflight",
            ),
            MobsExtension::BiomeSpawner => (
                std::mem::offset_of!(abi::MobsV1, biome_spawner_position),
                "moddedmc:mobs.biome_spawner",
            ),
            MobsExtension::Persistence => (
                std::mem::offset_of!(abi::MobsV1, set_persistent),
                "moddedmc:mobs.persistence",
            ),
            MobsExtension::ZeroThrownSnowballContact => (
                std::mem::offset_of!(abi::MobsV1, consume_zero_thrown_snowball_contact),
                "moddedmc:mobs.zero_thrown_snowball_contact",
            ),
        };
        if self.0.size >= end + size_of::<usize>() {
            Ok(())
        } else {
            Err(InterfaceUnavailable { name, version: 1 })
        }
    }

    // `on_death` to `make_persistent` need `MobsExtension::Taming`.

    /// Sum enabled vanilla and mod biome spawn weights in the given category.
    /// Pass an empty namespace to include every entry.
    pub fn spawn_pool_weight(
        self,
        world: World<'_>,
        position: crate::Pos,
        category: SpawnCategory,
        excluded_namespace: &str,
    ) -> Option<i64> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, spawn_pool_weight))?;
        // SAFETY: the field is size checked and the world and strings are borrowed.
        let weight = unsafe {
            ((&raw const (*api).spawn_pool_weight).read())(
                world.raw(),
                position,
                s(category.name()),
                s(excluded_namespace),
            )
        };
        (weight >= 0).then_some(weight)
    }

    /// Read authored, positive rows from an actually loaded biome. No chunks
    /// are generated; an unavailable query is distinct from an empty table.
    pub fn biome_spawn_entries(
        self,
        world: World<'_>,
        origin: crate::Pos,
        category: &str,
    ) -> Option<Vec<BiomeSpawnEntry>> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, biome_spawn_entries))?;
        let mut list = Vec::new();
        // SAFETY: the field is checked, and the world and row sink are borrowed.
        unsafe {
            ((&raw const (*api).biome_spawn_entries).read())(
                world.raw(),
                origin,
                s(category),
                (&raw mut list).cast(),
                collect_biome_spawn_entry,
            )
        }
        .then_some(list)
    }

    /// Check one active biome row at a different loaded destination using its
    /// native spawner rules, without charging its natural cap or creating a mob.
    pub fn biome_spawner_position(
        self,
        world: World<'_>,
        origin: crate::Pos,
        destination: crate::Pos,
        category: &str,
        kind: &str,
    ) -> bool {
        self.0
            .upto(std::mem::offset_of!(abi::MobsV1, biome_spawner_position))
            .is_some_and(|api| {
                // SAFETY: the table field is checked and all inputs are borrowed.
                unsafe {
                    ((&raw const (*api).biome_spawner_position).read())(
                        world.raw(),
                        origin,
                        destination,
                        s(category),
                        s(kind),
                    )
                }
            })
    }


    /// Require the read-only loaded logical mob viewer query.
    pub fn require_tracked_living_kind(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobsV1, has_tracked_living_kind))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mobs.has_tracked_living_kind",
                version: 1,
            })
    }

    /// Is a live loaded mob of this registered kind tracked by at least one
    /// real player in this world? None for an unknown kind or older host.
    pub fn has_tracked_living_kind(self, world: World<'_>, kind: &str) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, has_tracked_living_kind))?;
        // SAFETY: the world and kind are borrowed for this read-only query.
        match unsafe { ((&raw const (*api).has_tracked_living_kind).read())(world.raw(), s(kind)) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Add `spawn` to the biome spawn pools, with `rule` deciding each position. Needs
    /// `MobsExtension::NaturalSpawns`.
    pub fn add_spawn(
        self,
        reg: &mut Registry<'_>,
        spawn: &Spawn<'_>,
        rule: SpawnRule,
    ) -> Result<(), RegistrationError> {
        if self
            .require_extension(MobsExtension::NaturalSpawns)
            .is_err()
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        let _ = SPAWN_RULE.set(rule);
        let def = spawn_definition(spawn, spawn.biomes);
        // SAFETY: the size is checked; registration and the definition are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_spawn).read())(reg.reg, &raw const def, spawn_rule)
        })
    }

    /// Open a villager carrier's trading screen for `player`. Non-empty `offers` (vanilla's saved
    /// `Offers` compound as NBT) replace its offers first. Needs `MobsExtension::Trading`.
    pub fn open_trades(self, mob: Entity<'_>, player: Entity<'_>, offers: &[u8]) -> bool {
        if self.require_extension(MobsExtension::Trading).is_err() {
            return false;
        }
        // SAFETY: the size is checked; both entities and the bytes are live for the call.
        unsafe {
            ((&raw const (*self.0.ptr).open_trades).read())(
                mob.raw(),
                player.raw(),
                abi::Str::new(offers),
            )
        }
    }

    /// Replace the saved offers without opening a merchant screen.
    pub fn replace_trade_offers(self, mob: Entity<'_>, offers: &[u8]) -> bool {
        if self.require_extension(MobsExtension::TradeRestock).is_err() {
            return false;
        }
        // SAFETY: the appended field is present; the entity and bytes are borrowed.
        unsafe {
            ((&raw const (*self.0.ptr).replace_trade_offers).read())(
                mob.raw(),
                abi::Str::new(offers),
            )
        }
    }

    /// Set an untraded villager's profession using a workstation's default state.
    /// Use `minecraft:air` to remove the workstation.
    pub fn villager_workstation(self, mob: Entity<'_>, block: &str) -> bool {
        if self
            .require_extension(MobsExtension::VillagerMerchant)
            .is_err()
        {
            return false;
        }
        // SAFETY: the extension is present and both arguments are borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).villager_workstation).read())(mob.raw(), s(block)) }
    }

    /// Generate initial native offers if needed, returning true when offers are available.
    pub fn villager_ensure_offers(self, mob: Entity<'_>) -> bool {
        if self
            .require_extension(MobsExtension::VillagerMerchant)
            .is_err()
        {
            return false;
        }
        // SAFETY: the extension is present and the entity is borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).villager_ensure_offers).read())(mob.raw()) }
    }

    /// Advance one career level if the recorded XP meets the native threshold.
    pub fn villager_advance_career(self, mob: Entity<'_>) -> bool {
        if self
            .require_extension(MobsExtension::VillagerMerchant)
            .is_err()
        {
            return false;
        }
        // SAFETY: the extension is present and the entity is borrowed for the call.
        unsafe { ((&raw const (*self.0.ptr).villager_advance_career).read())(mob.raw()) }
    }

    /// Resolve a state through the point-of-interest registry.
    ///
    /// Returns `None` when the state has no POI, or `minecraft:none` when the
    /// POI has no matching profession.
    pub fn workstation_profession(self, state: u32) -> Option<String> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, workstation_profession))?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the appended function and synchronous sink are valid.
        unsafe { ((&raw const (*api).workstation_profession).read())(state, sink) }.then_some(())?;
        String::from_utf8(bytes).ok()
    }

    /// Reroll the active native villager's offers for this player's merchant screen.
    pub fn cycle_current_villager_offers(self, player: Entity<'_>) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            cycle_current_villager_offers
        )) else {
            return false;
        };
        // SAFETY: the appended function and player handle are live for the call.
        unsafe { ((&raw const (*api).cycle_current_villager_offers).read())(player.raw()) }
    }

    /// Reroll the current merchant screen's offers if it has zero XP and no active offer.
    pub fn villager_cycle_offers(self, mob: Entity<'_>, player: Entity<'_>) -> bool {
        if self
            .require_extension(MobsExtension::VillagerMerchant)
            .is_err()
        {
            return false;
        }
        // SAFETY: the extension is present and both entities are borrowed for the call.
        unsafe {
            ((&raw const (*self.0.ptr).villager_cycle_offers).read())(mob.raw(), player.raw())
        }
    }

    /// Prepare the native merchant state of a stored villager without spawning it.
    /// None preserves the profession; air clears an inexperienced villager's workstation.
    /// Set advance to append the next level's offers if the saved XP qualifies.
    pub fn villager_saved_update(
        self,
        world: World<'_>,
        at: [f64; 3],
        saved: &[u8],
        workstation: Option<&str>,
        advance: bool,
    ) -> Option<Vec<u8>> {
        self.require_extension(MobsExtension::VillagerSavedMerchant)
            .ok()?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the extension is present and all inputs and the sink are live for the call.
        unsafe {
            ((&raw const (*self.0.ptr).villager_saved_update).read())(
                world.raw(),
                abi::Vec3(at),
                abi::Str::new(saved),
                s(workstation.unwrap_or("")),
                advance,
                sink,
            )
        }
        .then_some(bytes)
    }

    /// Grant `criterion` of the advancement `advancement` (a full id, such as a datapack's
    /// `mymod:tame_dragon`) to `player`. True when this granted it. Needs
    /// `MobsExtension::Advancements`.
    pub fn award_advancement(self, player: Entity<'_>, advancement: &str, criterion: &str) -> bool {
        if self.require_extension(MobsExtension::Advancements).is_err() {
            return false;
        }
        // SAFETY: the size is checked; the player and strings are live for the call.
        unsafe {
            ((&raw const (*self.0.ptr).award_advancement).read())(
                player.raw(),
                abi::Str::new(advancement.as_bytes()),
                abi::Str::new(criterion.as_bytes()),
            )
        }
    }

    /// Register a non-vanilla criterion trigger ID during mod registration.
    pub fn register_criterion_trigger(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            register_criterion_trigger
        )) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: the table field is present and the registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_criterion_trigger).read())(reg.reg, s(id))
        })
    }

    /// Fire a registered criterion with a JSON object payload (use "{}" for
    /// an event without arguments). For custom-stat conditions, include the
    /// current nonnegative total as count; the host evaluates inclusive bounds.
    /// True means the event was accepted.
    pub fn fire_criterion_trigger(self, player: Entity<'_>, id: &str, payload: &str) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, fire_criterion_trigger))
        else {
            return false;
        };
        // SAFETY: the entity and strings are borrowed for this call.
        unsafe {
            ((&raw const (*api).fire_criterion_trigger).read())(player.raw(), s(id), s(payload))
        }
    }

    /// Register a namespaced statistic stored with the player's native data.
    pub fn register_custom_stat(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, register_custom_stat))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: the table field is present and registration is live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_custom_stat).read())(reg.reg, s(id))
        })
    }

    /// Read a registered custom statistic for a live player.
    pub fn custom_stat(self, player: Entity<'_>, id: &str) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, custom_stat))?;
        // SAFETY: the table field is present and the arguments are borrowed.
        let value = unsafe { ((&raw const (*api).custom_stat).read())(player.raw(), s(id)) };
        (value >= 0).then_some(value)
    }

    /// Increment a registered custom statistic and return the committed total.
    /// Zero returns the current total, and positive overflow saturates at `i32::MAX`.
    /// Negative amounts, unknown IDs and non-player entities return `None`.
    pub fn increment_custom_stat(self, player: Entity<'_>, id: &str, amount: i32) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, increment_custom_stat))?;
        // SAFETY: the table field is present and the arguments are borrowed.
        let value = unsafe {
            ((&raw const (*api).increment_custom_stat).read())(player.raw(), s(id), amount)
        };
        (value >= 0).then_some(value)
    }

    /// Fire a custom-stat criterion using the player's current committed total.
    /// Requires CustomStatistics and CriterionTriggers; true means accepted.
    pub fn fire_custom_stat_criterion(
        self,
        player: Entity<'_>,
        trigger_id: &str,
        stat_id: &str,
    ) -> bool {
        let Some(count) = self.custom_stat(player, stat_id) else {
            return false;
        };
        let payload =
            format!(r#"{{"type":"minecraft:custom","value":"{stat_id}","count":{count}}}"#);
        self.fire_criterion_trigger(player, trigger_id, &payload)
    }

    /// Inspect the lethal hit within the mob's registered death callback.
    pub fn death_source(self, mob: Entity<'_>) -> Option<DeathSource> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, death_source))?;
        let mut data = Vec::new();
        let mut direct = -1;
        let mut causing = -1;
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: entity and writable outputs are borrowed for the call.
        if !unsafe {
            ((&raw const (*api).death_source).read())(
                mob.raw(),
                &raw mut direct,
                &raw mut causing,
                sink,
            )
        } {
            return None;
        }
        Some(DeathSource {
            damage_type: String::from_utf8(data).ok()?,
            direct: (direct != -1).then_some(direct),
            causing: (causing != -1).then_some(causing),
        })
    }

    /// Last living target damaged by this entity, as (entity id, game time).
    pub fn last_hurt_mob(self, mob: Entity<'_>) -> Option<(i32, i64)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, last_hurt_mob))?;
        let mut timestamp = 0;
        // SAFETY: the field is present, the entity is borrowed and the output is writable.
        let id =
            unsafe { ((&raw const (*api).last_hurt_mob).read())(mob.raw(), &raw mut timestamp) };
        (id >= 0).then_some((id, timestamp))
    }

    /// Whether the mob is within an active native raid.
    pub fn active_raid(self, world: World<'_>, mob: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, active_raid))?;
        // SAFETY: field is size checked, handles are borrowed for the call.
        Some(unsafe { ((&raw const (*api).active_raid).read())(world.raw(), mob.raw()) })
    }

    /// Whether an entity is a member of a live active raid.
    pub fn raid_member(self, world: World<'_>, entity: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, raid_member))?;
        // SAFETY: field is size checked; both handles are borrowed.
        Some(unsafe { ((&raw const (*api).raid_member).read())(world.raw(), entity.raw()) })
    }

    /// Activate native patrol goals for a live raider outside an active raid.
    /// A leader must be eligible and receives the native captain banner.
    pub fn configure_raider_patrol(
        self,
        mob: Entity<'_>,
        target: abi::Pos,
        leader: bool,
        can_join_raid: bool,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, configure_raider_patrol))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the entity is borrowed.
        unsafe {
            ((&raw const (*api).configure_raider_patrol).read())(
                mob.raw(),
                target,
                leader,
                can_join_raid,
            )
        }
    }

    /// Configure a live raider's patrol target, leadership and raid eligibility while
    /// preserving all equipment. Uses the same state validation as `configure_raider_patrol`.
    /// Requires `MobsExtension::RaiderPatrolState`. Returns false if unavailable or rejected.
    pub fn configure_raider_patrol_state(
        self,
        mob: Entity<'_>,
        target: abi::Pos,
        leader: bool,
        can_join_raid: bool,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            configure_raider_patrol_state
        )) else {
            return false;
        };
        // SAFETY: the field is size checked and the entity is borrowed.
        unsafe {
            ((&raw const (*api).configure_raider_patrol_state).read())(
                mob.raw(),
                target,
                leader,
                can_join_raid,
            )
        }
    }

    /// Whether a live raider is the recorded leader of its active native raid wave.
    pub fn raid_wave_leader(self, mob: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, raid_wave_leader))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        Some(unsafe { ((&raw const (*api).raid_wave_leader).read())(mob.raw()) })
    }

    /// Native village proximity at a loaded position, in Chebyshev distance between
    /// 16-block sections. Returns None for an unavailable cell or a distance above six.
    pub fn close_to_village(self, world: World<'_>, pos: abi::Pos, sections: u32) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, close_to_village))?;
        // SAFETY: the field is size checked and the world is borrowed.
        match unsafe { ((&raw const (*api).close_to_village).read())(world.raw(), pos, sections) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Read a native villager's remembered POI in its current dimension.
    /// Use a world query to check whether the remembered block is loaded.
    pub fn villager_poi(self, villager: Entity<'_>, kind: VillagerPoi) -> Option<abi::Pos> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, villager_poi))?;
        let mut position = abi::Pos { x: 0, y: 0, z: 0 };
        // SAFETY: the field is size checked, the entity is borrowed and the output is writable.
        unsafe {
            ((&raw const (*api).villager_poi).read())(villager.raw(), kind as u8, &raw mut position)
        }
        .then_some(position)
    }

    /// Signal a village alarm to this villager or end it. The native brain
    /// selects Hide or Meet and retains its usual scheduling and requirements.
    pub fn set_villager_alarm(self, villager: Entity<'_>, alarm: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_villager_alarm))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the entity is borrowed.
        unsafe { ((&raw const (*api).set_villager_alarm).read())(villager.raw(), alarm) }
    }

    /// Read the environment's raid permission at a loaded position. Gamerules
    /// and player eligibility are independent of this query.
    pub fn raid_environment_allows_start(self, world: World<'_>, pos: abi::Pos) -> Option<bool> {
        let api = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            raid_environment_allows_start
        ))?;
        // SAFETY: the field is size checked and the world is borrowed.
        match unsafe {
            ((&raw const (*api).raid_environment_allows_start).read())(world.raw(), pos)
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Spawn a leased carrier that never applies native projectile effects.
    pub fn spawn_controlled_projectile(
        self,
        world: World<'_>,
        kind: &str,
        owner: i32,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Option<i32> {
        let api = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            spawn_controlled_projectile
        ))?;
        // SAFETY: size checked, borrowed world and string.
        let id = unsafe {
            ((&raw const (*api).spawn_controlled_projectile).read())(
                world.raw(),
                s(kind),
                owner,
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        };
        (id >= 0).then_some(id)
    }

    /// Sweep the carrier against collider blocks and eligible entities. The
    /// mod owns the impact decision; no native damage or block effects run.
    pub fn step_controlled_projectile<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        filter: F,
    ) -> Option<ProjectileStep> {
        use std::ffi::c_void;
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: the host calls synchronously, within the filter's lifetime.
            let filter = unsafe { &*context.cast::<F>() };
            guard("projectile collision filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let api = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            step_controlled_projectile
        ))?;
        let mut out = abi::Vec3([0.0; 3]);
        // SAFETY: size checked; carrier, filter and output live for this call.
        let result = unsafe {
            ((&raw const (*api).step_controlled_projectile).read())(
                projectile.raw(),
                abi::Vec3(velocity),
                (&raw const filter).cast(),
                accept::<F>,
                &raw mut out,
            )
        };
        match result {
            0 => Some(ProjectileStep::Miss(out.0)),
            1 => Some(ProjectileStep::Block(out.0)),
            2 => Some(ProjectileStep::Entity(out.0)),
            _ => None,
        }
    }

    /// Sweep and return the exact hit target and its part damage multiplier, if any.
    pub fn step_controlled_projectile_hit<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        filter: F,
    ) -> Option<(ProjectileStep, Option<(i32, f32)>)> {
        use std::ffi::c_void;
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: the host calls synchronously, within the filter's lifetime.
            let filter = unsafe { &*context.cast::<F>() };
            guard("projectile collision filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let api = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            step_controlled_projectile_hit
        ))?;
        let mut out = abi::Vec3([0.0; 3]);
        let mut target = -1;
        let mut multiplier = 1.0;
        // SAFETY: size checked; all pointers are borrowed for this synchronous call.
        let result = unsafe {
            ((&raw const (*api).step_controlled_projectile_hit).read())(
                projectile.raw(),
                abi::Vec3(velocity),
                (&raw const filter).cast(),
                accept::<F>,
                &raw mut out,
                &raw mut target,
                &raw mut multiplier,
            )
        };
        match result {
            0 => Some((ProjectileStep::Miss(out.0), None)),
            1 => Some((ProjectileStep::Block(out.0), None)),
            2 => Some((ProjectileStep::Entity(out.0), Some((target, multiplier)))),
            _ => None,
        }
    }

    /// Sweep against living targets and opted-in native actors, returning the
    /// region index. With block_impact, native block callbacks and game events
    /// run on terrain contact; the mod still owns projectile damage/removal.
    pub fn step_controlled_projectile_contact<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        block_impact: bool,
        filter: F,
    ) -> Option<ProjectileContact> {
        self.controlled_contact(projectile, velocity, block_impact, None, filter)
    }

    /// Sweep a leased projectile against native pickable entities and damageable
    /// mod actors. Use a zero margin for exact hitboxes. Applies no impact effects.
    pub fn step_controlled_projectile_with_margin<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        margin: f64,
        filter: F,
    ) -> Option<ProjectileContact> {
        self.controlled_contact(projectile, velocity, false, Some(margin), filter)
    }

    fn controlled_contact<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        block_impact: bool,
        margin: Option<f64>,
        filter: F,
    ) -> Option<ProjectileContact> {
        use std::ffi::c_void;
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: host borrows the filter for this synchronous call.
            let filter = unsafe { &*context.cast::<F>() };
            guard("projectile collision filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let mut out = abi::ControlledProjectileContact {
            position: abi::Vec3([0.; 3]),
            target: -1,
            region: -1,
            damage_multiplier: 1.0,
            block: abi::Pos::default(),
            world_border: false,
        };
        // SAFETY: table size checked, filter and output borrowed synchronously.
        let result = unsafe {
            if let Some(margin) = margin {
                let api = self.0.upto(std::mem::offset_of!(
                    abi::MobsV1,
                    step_controlled_projectile_with_margin
                ))?;
                ((&raw const (*api).step_controlled_projectile_with_margin).read())(
                    projectile.raw(),
                    abi::Vec3(velocity),
                    margin,
                    (&raw const filter).cast(),
                    accept::<F>,
                    &raw mut out,
                )
            } else {
                let api = self.0.upto(std::mem::offset_of!(
                    abi::MobsV1,
                    step_controlled_projectile_contact
                ))?;
                ((&raw const (*api).step_controlled_projectile_contact).read())(
                    projectile.raw(),
                    abi::Vec3(velocity),
                    (&raw const filter).cast(),
                    accept::<F>,
                    block_impact,
                    &raw mut out,
                )
            }
        };
        match result {
            0 => Some(ProjectileContact::Miss(out.position.0)),
            1 => Some(ProjectileContact::Block {
                position: out.position.0,
                block: (!out.world_border).then_some(out.block),
            }),
            2 => Some(ProjectileContact::Entity {
                position: out.position.0,
                target: out.target,
                region: usize::try_from(out.region).ok(),
                multiplier: out.damage_multiplier,
            }),
            _ => None,
        }
    }

    /// Dispatch native block behavior after the mod has confirmed a block hit.
    /// The leased carrier must be at the exact contact point. The caller owns
    /// the game event, damage and projectile removal.
    pub fn controlled_projectile_block_callback(
        self,
        projectile: Entity<'_>,
        block: abi::Pos,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            controlled_projectile_block_callback
        )) else {
            return false;
        };
        // SAFETY: the field is present and the carrier is borrowed synchronously.
        unsafe {
            ((&raw const (*api).controlled_projectile_block_callback).read())(
                projectile.raw(),
                block,
            )
        }
    }

    /// Check the leased carrier's native permission before applying a custom
    /// block effect. A missing interface, live carrier or loaded cell denies it.
    pub fn previous_projectile_hit<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        from: [f64; 3],
        to: [f64; 3],
        stop: [f64; 3],
        filter: F,
    ) -> Option<(i32, [f64; 3], abi::MultipartRegion)> {
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const std::ffi::c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: the host borrows the filter for this synchronous call.
            let filter = unsafe { &*context.cast::<F>() };
            guard("previous projectile collision filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, previous_projectile_hit))?;
        let mut position = abi::Vec3([0.0; 3]);
        let mut region = abi::MultipartRegion {
            min: [0.0; 3],
            max: [0.0; 3],
            damage_multiplier: 1.0,
        };
        // SAFETY: the table is size checked, the filter and outputs are borrowed.
        let id = unsafe {
            ((&raw const (*api).previous_projectile_hit).read())(
                projectile.raw(),
                abi::Vec3(from),
                abi::Vec3(to),
                abi::Vec3(stop),
                (&raw const filter).cast(),
                accept::<F>,
                &raw mut position,
                &raw mut region,
            )
        };
        (id >= 0).then_some((id, position.0, region))
    }

    pub fn controlled_projectile_may_interact(
        self,
        projectile: Entity<'_>,
        block: abi::Pos,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            controlled_projectile_may_interact
        )) else {
            return false;
        };
        // SAFETY: the field is present and the carrier is borrowed synchronously.
        unsafe {
            ((&raw const (*api).controlled_projectile_may_interact).read())(projectile.raw(), block)
        }
    }

    /// Return true from the callback to prevent the native impact.
    pub fn on_projectile_impact(
        self,
        reg: &mut Registry<'_>,
        handler: ProjectileImpactHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, on_projectile_impact))
            .ok_or(RegistrationError::InvalidDefinition)?;
        PROJECTILE_IMPACT
            .set(handler)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration is active and field size was checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_projectile_impact).read())(reg.reg, projectile_impact)
        })
    }

    /// Sweep an actor against blocks and living targets without running vanilla effects.
    pub fn step_effect_projectile<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        margin: f64,
        block_first: bool,
        filter: F,
    ) -> Option<ProjectileStep> {
        use std::ffi::c_void;
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: filter is borrowed for the synchronous host call.
            let filter = unsafe { &*context.cast::<F>() };
            guard("effect projectile filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, step_effect_projectile))?;
        let mut out = abi::Vec3([0.0; 3]);
        // SAFETY: field size checked and all handles and context are borrowed.
        let result = unsafe {
            ((&raw const (*api).step_effect_projectile).read())(
                projectile.raw(),
                abi::Vec3(velocity),
                margin,
                block_first,
                (&raw const filter).cast(),
                accept::<F>,
                &raw mut out,
            )
        };
        match result {
            0 => Some(ProjectileStep::Miss(out.0)),
            1 => Some(ProjectileStep::Block(out.0)),
            2 => Some(ProjectileStep::Entity(out.0)),
            _ => None,
        }
    }

    /// Advance a persistent effect actor and return its first exact contact.
    pub fn step_effect_projectile_contact<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        margin: f64,
        filter: F,
    ) -> Option<EffectProjectileContact> {
        use std::ffi::c_void;
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: filter is borrowed for the synchronous host call.
            let filter = unsafe { &*context.cast::<F>() };
            guard("effect projectile filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let api = self.0.upto(std::mem::offset_of!(
            abi::MobsV1,
            step_effect_projectile_contact
        ))?;
        let mut out = abi::EffectProjectileContact {
            position: abi::Vec3([0.0; 3]),
            target: -1,
            block: abi::Pos::default(),
            face: -1,
        };
        // SAFETY: the checked field borrows the actor, filter and output synchronously.
        let result = unsafe {
            ((&raw const (*api).step_effect_projectile_contact).read())(
                projectile.raw(),
                abi::Vec3(velocity),
                margin,
                (&raw const filter).cast(),
                accept::<F>,
                &raw mut out,
            )
        };
        match result {
            0 => Some(EffectProjectileContact::Miss(out.position.0)),
            1 => Some(EffectProjectileContact::Block {
                position: out.position.0,
                block_face: u8::try_from(out.face).ok().map(|face| (out.block, face)),
            }),
            2 => Some(EffectProjectileContact::Entity {
                position: out.position.0,
                target: out.target,
            }),
            _ => None,
        }
    }

    /// Apply living knockback along a shot and optionally set hurt immunity.
    pub fn projectile_knockback(
        self,
        target: Entity<'_>,
        strength: f64,
        direction: [f64; 2],
        immunity: Option<i32>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, projectile_knockback))
        else {
            return false;
        };
        // SAFETY: the field is present and target is borrowed.
        unsafe {
            ((&raw const (*api).projectile_knockback).read())(
                target.raw(),
                strength,
                direction[0],
                direction[1],
                immunity.unwrap_or(-1),
            )
        }
    }

    /// Try one random teleport position with the native occupancy and event checks.
    pub fn try_random_teleport(
        self,
        target: Entity<'_>,
        position: [f64; 3],
        particles: bool,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, try_random_teleport))
        else {
            return false;
        };
        // SAFETY: the field is present and target is borrowed.
        unsafe {
            ((&raw const (*api).try_random_teleport).read())(
                target.raw(),
                abi::Vec3(position),
                particles,
            )
        }
    }

    /// Start conversion when the target is a zombie villager with Weakness.
    pub fn try_cure_zombie_villager(
        self,
        target: Entity<'_>,
        starter: [u8; 16],
        ticks: i32,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, try_cure_zombie_villager))
        else {
            return false;
        };
        // SAFETY: the field is present and both target and starter are borrowed.
        unsafe {
            ((&raw const (*api).try_cure_zombie_villager).read())(
                target.raw(),
                &raw const starter,
                ticks,
            )
        }
    }

    /// Apply one instantaneous effect with the native healing or damage rules.
    pub fn apply_instant_effect(self, target: Entity<'_>, id: &str, amplifier: u8) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, apply_instant_effect))
        else {
            return false;
        };
        // SAFETY: the field is present and both target and id are borrowed.
        unsafe { ((&raw const (*api).apply_instant_effect).read())(target.raw(), s(id), amplifier) }
    }

    /// Check the exact falling state before taking a block from the world.
    /// A supplied source must be loaded, match this state and hold no native
    /// block entity or gameplay payload. This neither takes nor reserves it.
    /// Only use no source for already detached or intrinsically stateless material.
    pub fn can_spawn_falling_block(
        self,
        world: World<'_>,
        state: u32,
        source: Option<Pos>,
    ) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, can_spawn_falling_block))?;
        // SAFETY: the appended field is present; source and world are borrowed until return.
        Some(unsafe {
            ((&raw const (*api).can_spawn_falling_block).read())(
                world.raw(),
                state,
                source.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            )
        })
    }

    /// Spawn a native falling block without taking a block from the world.
    pub fn spawn_falling_block(
        self,
        world: World<'_>,
        position: [f64; 3],
        state: u32,
    ) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, spawn_falling_block))?;
        // SAFETY: the field is present and world is borrowed.
        let id = unsafe {
            ((&raw const (*api).spawn_falling_block).read())(
                world.raw(),
                abi::Vec3(position),
                state,
            )
        };
        (id >= 0).then_some(id)
    }

    /// Renew this source's transient wire power. Empty positions release its wires.
    pub fn power_beam_wires(
        self,
        world: World<'_>,
        source: Entity<'_>,
        wires: &[abi::Pos],
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, power_beam_wires))
        else {
            return false;
        };
        // SAFETY: the world, source and positions are borrowed for the call.
        unsafe {
            ((&raw const (*api).power_beam_wires).read())(
                world.raw(),
                source.raw(),
                wires.as_ptr(),
                wires.len(),
            )
        }
    }

    /// Replace origin-relative world-axis-aligned melee regions. Empty restores vanilla targeting.
    pub fn set_multipart_regions(self, mob: Entity<'_>, regions: &[abi::MultipartRegion]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_multipart_regions))
        else {
            return false;
        };
        // SAFETY: the mob and slice are borrowed for this synchronous call.
        unsafe {
            ((&raw const (*api).set_multipart_regions).read())(
                mob.raw(),
                regions.as_ptr(),
                regions.len(),
            )
        }
    }

    /// Whether the native movement tick collided with a block.
    pub fn movement_collided(self, mob: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, movement_collided))?;
        // SAFETY: the entity is borrowed for this synchronous call.
        Some(unsafe { ((&raw const (*api).movement_collided).read())(mob.raw()) })
    }

    /// Apply damage using separate direct and causing source entities.
    pub fn hurt_from(
        self,
        target: Entity<'_>,
        direct: Entity<'_>,
        causing: Entity<'_>,
        damage_type: &str,
        amount: f32,
    ) -> Option<bool> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, hurt_from))?;
        // SAFETY: all handles and the string are borrowed for this call.
        Some(unsafe {
            ((&raw const (*api).hurt_from).read())(
                target.raw(),
                direct.raw(),
                causing.raw(),
                s(damage_type),
                amount,
            )
        })
    }

    /// Remembered living attacker, as (entity id, game time).
    pub fn last_hurt_by_mob(self, mob: Entity<'_>) -> Option<(i32, i64)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, last_hurt_by_mob))?;
        let mut timestamp = 0;
        // SAFETY: the field is present, the entity is borrowed and the output is writable.
        let id =
            unsafe { ((&raw const (*api).last_hurt_by_mob).read())(mob.raw(), &raw mut timestamp) };
        (id >= 0).then_some((id, timestamp))
    }

    /// Record a living attacker without applying damage or changing the attacker's history.
    pub fn remember_attacker(self, mob: Entity<'_>, attacker: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, remember_attacker))?;
        // SAFETY: both handles are borrowed for the call and the field is present.
        Some(unsafe { ((&raw const (*api).remember_attacker).read())(mob.raw(), attacker.raw()) })
    }

    /// Vanilla kill credit, including the remembered attacker during its timeout.
    pub fn kill_credit(self, mob: Entity<'_>) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, kill_credit))?;
        // SAFETY: the field is present and the entity is borrowed.
        let id = unsafe { ((&raw const (*api).kill_credit).read())(mob.raw()) };
        (id >= 0).then_some(id)
    }

    /// Whether a player is sleeping.
    pub fn player_sleeping(self, player: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, player_sleeping))?;
        // SAFETY: the field is present and the entity is borrowed.
        match unsafe { ((&raw const (*api).player_sleeping).read())(player.raw()) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Sleep at the head of a nearby, unoccupied bed at night.
    pub fn start_bed_sleep(self, mob: Entity<'_>, bed: abi::Pos) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, start_bed_sleep))
        else {
            return false;
        };
        // SAFETY: field is present and the entity is borrowed.
        unsafe { ((&raw const (*api).start_bed_sleep).read())(mob.raw(), bed) }
    }

    /// Wake a sleeping mob and release its bed.
    pub fn stop_bed_sleep(self, mob: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, stop_bed_sleep))
        else {
            return false;
        };
        // SAFETY: field is present and the entity is borrowed.
        unsafe { ((&raw const (*api).stop_bed_sleep).read())(mob.raw()) }
    }

    /// Whether a non-player mob is sleeping in a bed.
    pub fn mob_sleeping(self, mob: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, mob_sleeping))?;
        // SAFETY: field is present and the entity is borrowed.
        match unsafe { ((&raw const (*api).mob_sleeping).read())(mob.raw()) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Observe completed native villager job-site work. True indicates an actual trade restock.
    pub fn on_villager_work(
        self,
        reg: &mut Registry<'_>,
        handler: VillagerWorkHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, on_villager_work))
            .ok_or(RegistrationError::InvalidDefinition)?;
        VILLAGER_WORK
            .set(handler)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration is active and the field is present.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_villager_work).read())(reg.reg, villager_work)
        })
    }

    /// Observe native advancement completion after the progress lock is released.
    pub fn on_advancement_completed(
        self,
        reg: &mut Registry<'_>,
        handler: AdvancementCompletedHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, on_advancement_completed))
            .ok_or(RegistrationError::InvalidDefinition)?;
        ADVANCEMENT_COMPLETED
            .set(handler)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration is active and the field is present.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_advancement_completed).read())(reg.reg, advancement_completed)
        })
    }

    /// Award experience at a world position.
    pub fn award_experience(
        self,
        world: World<'_>,
        position: [f64; 3],
        amount: u32,
    ) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, award_experience))?;
        // SAFETY: the field is present and the world is borrowed.
        Some(unsafe {
            ((&raw const (*api).award_experience).read())(world.raw(), abi::Vec3(position), amount)
        })
    }

    /// Increment a statistic identified by category and registry key, including
    /// registered mod items for item categories such as `minecraft:used`.
    pub fn award_stat(
        self,
        player: Entity<'_>,
        category: &str,
        stat: &str,
        amount: i32,
    ) -> Option<bool> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, award_stat))?;
        // SAFETY: the field is present and all inputs live through the call.
        Some(unsafe {
            ((&raw const (*api).award_stat).read())(
                player.raw(),
                abi::Str::new(category.as_bytes()),
                abi::Str::new(stat.as_bytes()),
                amount,
            )
        })
    }

    /// Read a boolean gamerule by its vanilla registry key.
    pub fn boolean_gamerule(self, world: World<'_>, rule: &str) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, boolean_gamerule))?;
        // SAFETY: the field is present and both inputs live through the call.
        match unsafe {
            ((&raw const (*api).boolean_gamerule).read())(
                world.raw(),
                abi::Str::new(rule.as_bytes()),
            )
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Hear deaths for a registered mob kind or for `minecraft:player`.
    /// Mob callbacks use the entity's persisted native kind.
    pub fn on_death(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: DeathHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, on_death)) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        {
            let mut guard = death_callbacks();
            let callbacks = guard.get_or_insert_with(BTreeMap::new);
            if callbacks.contains_key(kind) {
                return Err(RegistrationError::DuplicateId);
            }
            callbacks.insert(kind.to_owned(), handler);
        }
        // SAFETY: registration is live for the call and the trampoline is static.
        let registered = RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_death).read())(reg.reg, s(kind), death)
        });
        if registered.is_err()
            && let Some(callbacks) = death_callbacks().as_mut()
        {
            callbacks.remove(kind);
        }
        registered
    }

    /// Register a pure inventory planner for a saved root mob. The host removes
    /// its saved record and queues all returned stacks in one durable decision.
    /// The planner may be retried after rejection or restart and must not mutate
    /// world state. Do not debit or drop the same inventory in legacy callbacks.
    pub fn on_death_drops_journaled(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: DeathDropsHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, on_death_drops_journaled))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        {
            let mut guard = DEATH_DROPS.lock().unwrap_or_else(PoisonError::into_inner);
            let handlers = guard.get_or_insert_with(BTreeMap::new);
            if handlers.contains_key(kind) {
                return Err(RegistrationError::DuplicateId);
            }
            handlers.insert(kind.to_owned(), handler);
        }
        // SAFETY: registration is live and the trampoline is static.
        let result = RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_death_drops_journaled).read())(reg.reg, s(kind), death_drops)
        });
        if result.is_err()
            && let Some(handlers) = DEATH_DROPS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_mut()
        {
            handlers.remove(kind);
        }
        result
    }

    /// Observe native death animation ticks, including the final tick before removal.
    pub fn on_death_tick(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: DeathTickHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, on_death_tick))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        {
            let mut handlers = DEATH_TICKS.lock().unwrap_or_else(PoisonError::into_inner);
            if handlers.contains_key(kind) {
                return Err(RegistrationError::DuplicateId);
            }
            handlers.insert(kind.to_owned(), handler);
        }
        // SAFETY: registration is live and the trampoline is static.
        let result = RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_death_tick).read())(reg.reg, s(kind), death_tick)
        });
        if result.is_err() {
            DEATH_TICKS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(kind);
        }
        result
    }

    /// Initialize a bred child before insertion, with the initiating parent first.
    pub fn on_bred(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: BredHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, on_bred)) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        {
            let mut handlers = BRED.lock().unwrap_or_else(PoisonError::into_inner);
            if handlers.contains_key(kind) {
                return Err(RegistrationError::DuplicateId);
            }
            handlers.insert(kind.to_owned(), handler);
        }
        // SAFETY: registration is live and the trampoline is static.
        let result = RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_bred).read())(reg.reg, s(kind), bred)
        });
        if result.is_err() {
            BRED.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(kind);
        }
        result
    }

    /// Hear a successfully inserted natural or chunk-generation mob of this kind.
    pub fn on_spawned(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: SpawnedHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, on_spawned)) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        {
            let mut handlers = SPAWNED.lock().unwrap_or_else(PoisonError::into_inner);
            if handlers.contains_key(kind) {
                return Err(RegistrationError::DuplicateId);
            }
            handlers.insert(kind.to_owned(), handler);
        }
        // SAFETY: registration is live and the trampoline is static.
        let result = RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_spawned).read())(reg.reg, s(kind), spawned)
        });
        if result.is_err() {
            SPAWNED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(kind);
        }
        result
    }

    /// Hear the closing of a trade screen opened by this mob kind.
    pub fn on_merchant_close(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: MerchantCloseHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, on_merchant_close))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        {
            let mut handlers = MERCHANT_CLOSE
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if handlers.contains_key(kind) {
                return Err(RegistrationError::DuplicateId);
            }
            handlers.insert(kind.to_owned(), handler);
        }
        // SAFETY: registration is live and the trampoline is static.
        let result = RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_merchant_close).read())(reg.reg, s(kind), merchant_close)
        });
        if result.is_err() {
            MERCHANT_CLOSE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(kind);
        }
        result
    }

    /// Read the tame flag of a native animal without requiring it to have an owner.
    pub fn tame_status(self, entity: Entity<'_>, family: TameFamily) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, tame_status))?;
        // SAFETY: the table prefix is checked and entity is borrowed for the call.
        match unsafe { ((&raw const (*api).tame_status).read())(entity.raw(), family as u8) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn pet_owner(self, entity: Entity<'_>) -> Option<[u8; 16]> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, pet_owner))?;
        let mut out = [0; 16];
        // SAFETY: entity and output are borrowed for the call.
        unsafe { ((&raw const (*api).pet_owner).read())(entity.raw(), &raw mut out) }.then_some(out)
    }

    pub fn require_native_pet_state(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobsV1, update_native_pet))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mobs.update_native_pet",
                version: 1,
            })
    }

    /// The live vanilla anger timer is active. None means the mob lacks persistent anger.
    pub fn native_angry(self, entity: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, native_angry))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        match unsafe { ((&raw const (*api).native_angry).read())(entity.raw()) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Synchronize the owner and sitting state of a registered mob. Hosts with
    /// logical pet support also accept non-tamable vanilla carriers.
    pub fn update_native_pet(self, entity: Entity<'_>, owner: [u8; 16], sitting: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, update_native_pet))
        else {
            return false;
        };
        // SAFETY: the checked callback borrows the entity and owner through the call.
        unsafe {
            ((&raw const (*api).update_native_pet).read())(entity.raw(), &raw const owner, sitting)
        }
    }

    /// The native leash's current live holder.
    pub fn leash_holder(self, entity: Entity<'_>) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, leash_holder))?;
        // SAFETY: the size-gated entry borrows the live entity.
        let id = unsafe { ((&raw const (*api).leash_holder).read())(entity.raw()) };
        (id != 0).then_some(id)
    }

    /// Whether a tamable mob is ordered to sit.
    pub fn ordered_to_sit(self, entity: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, ordered_to_sit))
        else {
            return false;
        };
        // SAFETY: the size-gated entry borrows the live entity.
        unsafe { ((&raw const (*api).ordered_to_sit).read())(entity.raw()) }
    }

    /// The native controlling rider, when one exists.
    pub fn controlling_passenger(self, entity: Entity<'_>) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, controlling_passenger))?;
        // SAFETY: the size-gated entry borrows the live entity.
        let id = unsafe { ((&raw const (*api).controlling_passenger).read())(entity.raw()) };
        (id != 0).then_some(id)
    }

    pub fn team(self, entity: Entity<'_>) -> Option<String> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, team))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: entity and sink are borrowed for the call.
        unsafe { ((&raw const (*api).team).read())(entity.raw(), sink) }
            .then(|| String::from_utf8(data).ok())
            .flatten()
    }

    pub fn allied(self, entity: Entity<'_>, other: Entity<'_>) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, allied)) else {
            return false;
        };
        // SAFETY: both entities are borrowed for the call.
        unsafe { ((&raw const (*api).allied).read())(entity.raw(), other.raw()) }
    }

    pub fn set_seat_offset(self, mob: Entity<'_>, index: usize, offset: [f64; 3]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_seat_offset))
        else {
            return false;
        };
        // SAFETY: the mob is borrowed for the call.
        unsafe { ((&raw const (*api).set_seat_offset).read())(mob.raw(), index, abi::Vec3(offset)) }
    }

    /// Require rider-owned positioning on a current vehicle.
    pub fn require_rider_offset(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobsV1, set_rider_offset))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mobs.set_rider_offset",
                version: 1,
            })
    }

    /// Set the registered rider's own feet offset in world axes, relative to
    /// the current direct vehicle. The override is cleared on dismount.
    pub fn set_rider_offset(self, rider: Entity<'_>, vehicle: i32, offset: [f64; 3]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_rider_offset))
        else {
            return false;
        };
        // SAFETY: the size-checked callback borrows the rider for the call.
        unsafe {
            ((&raw const (*api).set_rider_offset).read())(rider.raw(), vehicle, abi::Vec3(offset))
        }
    }

    /// Configure stable local seats, retaining valid existing passenger assignments.
    pub fn configure_stable_seats(self, mob: Entity<'_>, seats: &[[f64; 3]]) -> bool {
        if self.require_extension(MobsExtension::StableSeats).is_err() {
            return false;
        }
        // SAFETY: the extension is checked and the borrowed array has the Vec3 layout.
        unsafe {
            ((&raw const (*self.0.ptr).configure_stable_seats).read())(
                mob.raw(),
                seats.as_ptr().cast(),
                seats.len(),
            )
        }
    }

    /// Mount in a specific vacant seat. The caller must validate the mob's admission rules.
    pub fn mount_stable_seat(self, mob: Entity<'_>, rider: Entity<'_>, index: usize) -> bool {
        if self.require_extension(MobsExtension::StableSeats).is_err() {
            return false;
        }
        // SAFETY: the extension is checked and both handles are borrowed for the call.
        unsafe {
            ((&raw const (*self.0.ptr).mount_stable_seat).read())(mob.raw(), rider.raw(), index)
        }
    }

    /// Stable index of a direct passenger.
    pub fn stable_passenger_seat(self, mob: Entity<'_>, passenger: i32) -> Option<usize> {
        self.require_extension(MobsExtension::StableSeats).ok()?;
        // SAFETY: the extension is checked and the mob handle is borrowed.
        usize::try_from(unsafe {
            ((&raw const (*self.0.ptr).stable_passenger_seat).read())(mob.raw(), passenger)
        })
        .ok()
    }

    /// The entity-relative interact-at hit, if supplied by the client in this callback.
    pub fn clicked_hit(self, mob: Entity<'_>) -> Option<[f64; 3]> {
        self.require_extension(MobsExtension::StableSeats).ok()?;
        let mut hit = abi::Vec3::default();
        // SAFETY: the extension is checked and the handle and output are borrowed.
        unsafe { ((&raw const (*self.0.ptr).mob_clicked_hit).read())(mob.raw(), &raw mut hit) }
            .then_some(hit.0)
    }

    pub fn set_dismount_offsets(self, mob: Entity<'_>, offsets: &[[f64; 3]]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_dismount_offsets))
        else {
            return false;
        };
        let offsets: Vec<_> = offsets.iter().copied().map(abi::Vec3).collect();
        // SAFETY: the mob and offsets are borrowed for the call.
        unsafe {
            ((&raw const (*api).set_dismount_offsets).read())(
                mob.raw(),
                offsets.as_ptr(),
                offsets.len(),
            )
        }
    }

    /// Use the native horse-style side search at dismount time.
    pub fn set_ground_side_dismount(self, mob: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_ground_side_dismount))
        else {
            return false;
        };
        // SAFETY: the mob is borrowed for the call.
        unsafe { ((&raw const (*api).set_ground_side_dismount).read())(mob.raw()) }
    }

    /// A recent world-space bone sample, optionally restricted to a reporter UUID.
    pub fn rig_bone_position(
        self,
        mob: Entity<'_>,
        bone: &str,
        reporter: Option<&[u8; 16]>,
    ) -> Option<[f64; 3]> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, rig_bone_position))?;
        let mut out = abi::Vec3([0.0; 3]);
        // SAFETY: the mob, bone, optional UUID and output are borrowed for this call.
        unsafe {
            ((&raw const (*api).rig_bone_position).read())(
                mob.raw(),
                abi::Str::from(bone),
                reporter.map_or(std::ptr::null(), std::ptr::from_ref),
                &raw mut out,
            )
        }
        .then_some(out.0)
    }

    pub fn uuid(self, entity: Entity<'_>) -> Option<[u8; 16]> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, uuid))?;
        let mut out = [0; 16];
        // SAFETY: the entity is live for this callback and `out` outlives the call.
        unsafe { ((&raw const (*api).uuid).read())(entity.raw(), &raw mut out) }.then_some(out)
    }

    /// The loaded entity with `uuid` in `world`.
    pub fn by_uuid(self, world: World<'_>, uuid: &[u8; 16]) -> Option<i32> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, by_uuid))?;
        // SAFETY: the world and the UUID are borrowed for the call.
        let id = unsafe { ((&raw const (*api).by_uuid).read())(world.raw(), uuid) };
        (id >= 0).then_some(id)
    }

    /// Signed age in ticks. Negative means a baby, positive is the remaining breeding cooldown.
    pub fn age(self, entity: Entity<'_>) -> Option<i32> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, age))?;
        let mut age = 0;
        // SAFETY: the entity and output are borrowed for the call.
        unsafe { ((&raw const (*api).age).read())(entity.raw(), &raw mut age) }.then_some(age)
    }

    pub fn set_age(self, entity: Entity<'_>, age: i32) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, set_age)) else {
            return false;
        };
        // SAFETY: the entity is borrowed for the call.
        unsafe { ((&raw const (*api).set_age).read())(entity.raw(), age) }
    }

    pub fn love_ticks(self, entity: Entity<'_>) -> Option<i32> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, love_ticks))?;
        let mut ticks = 0;
        // SAFETY: the entity and output are borrowed for the call.
        unsafe { ((&raw const (*api).love_ticks).read())(entity.raw(), &raw mut ticks) }
            .then_some(ticks)
    }

    pub fn is_in_love(self, entity: Entity<'_>) -> Option<bool> {
        self.love_ticks(entity).map(|ticks| ticks > 0)
    }

    pub fn ready_for_shearing(self, entity: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, ready_for_shearing))
        else {
            return false;
        };
        // SAFETY: the appended field was checked and the entity is borrowed.
        unsafe { ((&raw const (*api).ready_for_shearing).read())(entity.raw()) }
    }

    pub fn set_love_ticks(self, entity: Entity<'_>, ticks: i32) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_love_ticks))
        else {
            return false;
        };
        // SAFETY: the entity is borrowed for the call.
        unsafe { ((&raw const (*api).set_love_ticks).read())(entity.raw(), ticks) }
    }

    pub fn is_breeding_food(self, entity: Entity<'_>, item: &str) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, is_breeding_food))
        else {
            return false;
        };
        // SAFETY: the entity and item identifier are borrowed for the call.
        unsafe {
            ((&raw const (*api).is_breeding_food).read())(
                entity.raw(),
                abi::Str::new(item.as_bytes()),
            )
        }
    }

    /// Replace native carrier breeding with a goal for this registered logical species.
    pub fn add_breeding_goal(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        priority: u8,
        speed: f64,
    ) -> Result<(), RegistrationError> {
        self.require_extension(MobsExtension::LogicalBreeding)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the extension was checked; registration and the identifier are live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_breeding_goal).read())(reg.reg, s(kind), priority, speed)
        })
    }

    /// Register breeding for a logical species even if its carrier cannot be a baby.
    pub fn add_carrier_breeding_goal(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        priority: u8,
        speed: f64,
    ) -> Result<(), RegistrationError> {
        self.require_extension(MobsExtension::CarrierBreeding)
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the extension was checked; registration and the identifier are live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_carrier_breeding_goal).read())(
                reg.reg,
                s(kind),
                priority,
                speed,
            )
        })
    }

    /// Use native love, growth, and creative consumption after validating the held item.
    pub fn feed_breeding(
        self,
        mob: Entity<'_>,
        player: Entity<'_>,
        stack: &mut crate::interaction::Stack<'_>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, feed_breeding))
        else {
            return false;
        };
        // SAFETY: the entities and mutable callback stack are live for the call.
        unsafe { ((&raw const (*api).feed_breeding).read())(mob.raw(), player.raw(), stack.raw()) }
    }

    /// Register a replacement loot table for a chicken carrier's egg laying.
    pub fn set_egg_lay_table(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        table: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_egg_lay_table))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the registration and strings are live through the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).set_egg_lay_table).read())(reg.reg, s(kind), s(table))
        })
    }

    /// Health and max health of a living entity.
    pub fn health(self, entity: Entity<'_>) -> Option<(f32, f32)> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, health))?;
        let mut max = 0.0;
        // SAFETY: the entity is live for this callback and `max` outlives the call.
        let health = unsafe { ((&raw const (*api).health).read())(entity.raw(), &raw mut max) };
        (health >= 0.0).then_some((health, max))
    }

    pub fn heal(self, entity: Entity<'_>, amount: f32) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, heal)) else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).heal).read())(entity.raw(), amount) }
    }

    /// Direct passengers, the controlling one first.
    pub fn passengers(self, entity: Entity<'_>) -> Vec<i32> {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, passengers)) else {
            return Vec::new();
        };
        let mut ids = vec![0; 8];
        loop {
            // SAFETY: the entity is live and `ids` has the capacity passed.
            let count = unsafe {
                ((&raw const (*api).passengers).read())(entity.raw(), ids.as_mut_ptr(), ids.len())
            };
            if count <= ids.len() {
                ids.truncate(count);
                return ids;
            }
            ids.resize(count, 0);
        }
    }

    /// Hearts when `tamed`, smoke otherwise.
    pub fn tame_effect(self, world: World<'_>, entity: Entity<'_>, tamed: bool) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, tame_effect)) else {
            return false;
        };
        // SAFETY: the world and entity are live for this callback.
        unsafe { ((&raw const (*api).tame_effect).read())(world.raw(), entity.raw(), tamed) }
    }

    pub fn set_no_gravity(self, entity: Entity<'_>, no_gravity: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_no_gravity))
        else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).set_no_gravity).read())(entity.raw(), no_gravity) }
    }

    /// Set it burning for `ticks`; 0 puts it out.
    pub fn set_on_fire(self, entity: Entity<'_>, ticks: u32) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, set_on_fire)) else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).set_on_fire).read())(entity.raw(), ticks) }
    }

    pub fn reset_hurt_cooldown(self, entity: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, reset_hurt_cooldown))
        else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).reset_hurt_cooldown).read())(entity.raw()) }
    }

    /// A player's held movement keys (`PLAYER_INPUT_*` bits).
    pub fn player_input(self, player: Entity<'_>) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, player_input))?;
        // SAFETY: the entity is live for this callback.
        let bits = unsafe { ((&raw const (*api).player_input).read())(player.raw()) };
        (bits >= 0).then_some(bits)
    }

    /// Consume the first player's released jump charge for this mount.
    pub fn take_riding_jump(self, mob: Entity<'_>, rider: Entity<'_>) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, take_riding_jump))?;
        // SAFETY: both entities are live for this callback and the table has this field.
        let power =
            unsafe { ((&raw const (*api).take_riding_jump).read())(mob.raw(), rider.raw()) };
        (0..=100).contains(&power).then_some(power)
    }

    /// 0 survival, 1 creative, 2 adventure, 3 spectator.
    pub fn game_mode(self, player: Entity<'_>) -> Option<i32> {
        let api = self.0.upto(std::mem::offset_of!(abi::MobsV1, game_mode))?;
        // SAFETY: the entity is live for this callback.
        let mode = unsafe { ((&raw const (*api).game_mode).read())(player.raw()) };
        (mode >= 0).then_some(mode)
    }

    /// Plain text in the player's chat, or above the hotbar.
    pub fn message(self, player: Entity<'_>, text: &str, action_bar: bool) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobsV1, message)) else {
            return false;
        };
        // SAFETY: the entity is live and the text borrowed for the call.
        unsafe { ((&raw const (*api).message).read())(player.raw(), s(text), action_bar) }
    }

    /// Keep a mob from naturally despawning.
    pub fn make_persistent(self, mob: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, make_persistent))
        else {
            return false;
        };
        // SAFETY: the mob is live for this callback.
        unsafe { ((&raw const (*api).make_persistent).read())(mob.raw()) }
    }

    /// Set or clear the native, saved `PersistenceRequired` flag.
    ///
    /// Clearing it does not immediately remove the mob or override other vanilla
    /// persistence reasons (for example a custom name, vehicle or leash).
    /// Returns false for non-mobs or hosts without `MobsExtension::Persistence`.
    pub fn set_persistent(self, mob: Entity<'_>, persistent: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, set_persistent))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the mob is live for the callback.
        unsafe { ((&raw const (*api).set_persistent).read())(mob.raw(), persistent) }
    }

    pub fn add_mob(self, reg: &mut Registry<'_>, mob: &Mob<'_>) -> Result<(), RegistrationError> {
        let attributes: Vec<abi::MobAttribute> = mob
            .attributes
            .iter()
            .map(|&(id, value)| abi::MobAttribute { id: s(id), value })
            .collect();
        let def = abi::MobDefinition {
            id: s(mob.id),
            carrier: s(mob.carrier),
            attributes: attributes.as_ptr(),
            attribute_count: attributes.len(),
        };
        // SAFETY: registration and the borrowed definition are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_mob).read())(reg.reg, &def)
        })
    }

    /// Spawn a registered mob type or a vanilla mob; its entity id.
    pub fn spawn(self, world: World<'_>, kind: &str, position: [f64; 3]) -> Option<i32> {
        // SAFETY: the world is borrowed for this call.
        let id = unsafe {
            ((&raw const (*self.0.ptr).spawn).read())(world.raw(), s(kind), abi::Vec3(position))
        };
        (id >= 0).then_some(id)
    }

    /// Initialize and spawn a vanilla or logical mob with a fresh native spawn reason.
    /// This explicit spawn does not run natural spawn placement checks.
    pub fn spawn_with_reason(
        self,
        world: World<'_>,
        kind: &str,
        position: [f64; 3],
        reason: u32,
    ) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, spawn_with_reason))?;
        // SAFETY: the table is size checked and all arguments are live for this call.
        let id = unsafe {
            ((&raw const (*api).spawn_with_reason).read())(
                world.raw(),
                s(kind),
                abi::Vec3(position),
                reason,
            )
        };
        (id >= 0).then_some(id)
    }

    /// Observe fresh publication of a registered logical mob, borrowing its native RNG.
    /// Chunk reloads and dimension transfers do not call the handler.
    pub fn on_spawn_context(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: SpawnContextHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, on_spawn_context))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut handlers = SPAWN_CONTEXT.lock().unwrap_or_else(PoisonError::into_inner);
        if handlers.contains_key(kind) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the table is size checked and registration borrows the kind.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_spawn_context).read())(reg.reg, s(kind), spawn_context)
        })?;
        handlers.insert(kind.to_owned(), handler);
        Ok(())
    }

    /// Spawn a registered logical mob with the native conversion spawn reason.
    pub fn spawn_conversion(self, world: World<'_>, kind: &str, position: [f64; 3]) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, spawn_conversion))?;
        // SAFETY: the appended callback is size-checked and the world is borrowed.
        let id = unsafe {
            ((&raw const (*api).spawn_conversion).read())(world.raw(), s(kind), abi::Vec3(position))
        };
        (id >= 0).then_some(id)
    }

    /// The registered mob type of `entity`, if it is a mod mob.
    pub fn kind(self, entity: Entity<'_>) -> Option<&'static str> {
        // SAFETY: the entity is live for this callback; the host returns a static id.
        let kind = unsafe { ((&raw const (*self.0.ptr).kind).read())(entity.raw()).str() };
        (!kind.is_empty()).then_some(kind)
    }

    /// The mod's saved bytes on a mod mob.
    pub fn state(self, entity: Entity<'_>) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the sink collects bytes synchronously into the live Vec.
        unsafe { ((&raw const (*self.0.ptr).state).read())(entity.raw(), sink) }.then_some(data)
    }

    /// Replace them, at most [`MAX_STATE`] bytes. False when it isn't a mod mob.
    pub fn set_state(self, entity: Entity<'_>, state: &[u8]) -> bool {
        // SAFETY: the entity and bytes are borrowed for this call.
        unsafe { ((&raw const (*self.0.ptr).set_state).read())(entity.raw(), abi::Str::new(state)) }
    }

    /// Atomically replace the mob state and a registered, durably saved archive.
    /// Both owners must change; an unset mob state compares equal to empty bytes.
    /// The caller owns conservation in the opaque images. Requires JournaledState.
    pub fn compare_state_archive(
        self,
        entity: Entity<'_>,
        expected: &[u8],
        replacement: &[u8],
        archive: crate::saved_data::Key,
        archive_expected: &[u8],
        archive_replacement: &[u8],
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobsV1, compare_state_archive))
        else {
            return false;
        };
        // SAFETY: the entity and all byte slices are borrowed for the synchronous call.
        unsafe {
            ((&raw const (*api).compare_state_archive).read())(
                entity.raw(),
                abi::Str::new(expected),
                abi::Str::new(replacement),
                archive.0,
                abi::Str::new(archive_expected),
                abi::Str::new(archive_replacement),
            )
        }
    }
}

#[cfg(test)]
mod tracked_kind_tests {
    use super::*;

    #[test]
    fn tracked_living_kind_checks_complete_suffix() {
        let table = |size| {
            Mobs(InterfacePrefix {
                ptr: std::ptr::null(),
                size,
            })
        };
        let offset = std::mem::offset_of!(abi::MobsV1, has_tracked_living_kind);
        assert_eq!(
            offset,
            std::mem::offset_of!(abi::MobsV1, set_persistent) + size_of::<usize>()
        );
        let end = offset + size_of::<usize>();
        assert_eq!(
            std::mem::offset_of!(abi::MobsV1, consume_zero_thrown_snowball_contact),
            end
        );
        let old = table(offset);
        let truncated = table(end - 1);
        let complete = table(end);
        assert!(old.require_extension(MobsExtension::Persistence).is_ok());
        assert!(old.require_tracked_living_kind().is_err());
        assert!(truncated.require_tracked_living_kind().is_err());
        assert!(complete.require_tracked_living_kind().is_ok());
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn persistent_extension_preserves_the_previous_prefix() {
        let offset = std::mem::offset_of!(abi::MobsV1, set_persistent);
        assert_eq!(
            offset,
            std::mem::offset_of!(abi::MobsV1, biome_spawner_position) + size_of::<usize>()
        );
        let end = offset + size_of::<usize>();
        assert!(size_of::<abi::MobsV1>() >= end);

        // Only require_extension is called; it checks the advertised size and
        // does not dereference the table. Simulate the previous and new prefixes.
        let previous = Mobs(InterfacePrefix {
            ptr: std::ptr::null(),
            size: offset,
        });
        assert!(previous.require_extension(MobsExtension::Taming).is_ok());
        assert!(
            previous
                .require_extension(MobsExtension::BiomeSpawner)
                .is_ok()
        );
        let missing = previous
            .require_extension(MobsExtension::Persistence)
            .unwrap_err();
        assert_eq!(missing.name, "moddedmc:mobs.persistence");
        assert_eq!(missing.version, 1);
        let truncated = Mobs(InterfacePrefix {
            ptr: std::ptr::null(),
            size: end - 1,
        });
        assert!(
            truncated
                .require_extension(MobsExtension::Persistence)
                .is_err()
        );
        let complete = Mobs(InterfacePrefix {
            ptr: std::ptr::null(),
            size: end,
        });
        assert!(
            complete
                .require_extension(MobsExtension::Persistence)
                .is_ok()
        );
        let full = Mobs(InterfacePrefix {
            ptr: std::ptr::null(),
            size: size_of::<abi::MobsV1>(),
        });
        assert!(full.require_extension(MobsExtension::Persistence).is_ok());
    }
}

#[cfg(test)]
mod zero_thrown_snowball_contact_tests {
    use super::*;

    #[test]
    fn zero_thrown_snowball_contact_checks_complete_suffix() {
        let offset = std::mem::offset_of!(abi::MobsV1, consume_zero_thrown_snowball_contact);
        assert_eq!(
            offset,
            std::mem::offset_of!(abi::MobsV1, has_tracked_living_kind) + size_of::<usize>()
        );
        let end = offset + size_of::<usize>();
        assert_eq!(size_of::<abi::MobsV1>(), end);
        let table = |size| {
            Mobs(InterfacePrefix {
                ptr: std::ptr::null(),
                size,
            })
        };
        let previous = table(offset);
        assert!(previous.require_tracked_living_kind().is_ok());
        assert!(
            previous
                .require_extension(MobsExtension::Persistence)
                .is_ok()
        );
        assert!(
            previous
                .require_extension(MobsExtension::ZeroThrownSnowballContact)
                .is_err()
        );
        assert!(
            table(end - 1)
                .require_extension(MobsExtension::ZeroThrownSnowballContact)
                .is_err()
        );
        assert!(
            table(end)
                .require_extension(MobsExtension::ZeroThrownSnowballContact)
                .is_ok()
        );
    }
}
