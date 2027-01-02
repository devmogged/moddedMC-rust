//! AI for mod mobs: goals every mob of a type runs, and the walking, looking and targeting they
//! use.

use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, content::World,
    entities::Entity, guard, s,
};

mod stateful;
pub use stateful::{StatefulGoal, StatefulGoals, require_stateful_goals};

pub use abi::{SmoothSwimming, target_reason};
pub use abi::{goal_control, goal_phase, native_goal_kind, native_target_predicate};

/// Optional access to policy-controlled daytime bed rest for registered mobs.
#[derive(Clone, Copy)]
pub struct OrderedBedRest(&'static abi::OrderedBedRestV1);

/// Negotiate the separately named ordered-bed table without changing ordinary sleep.
pub fn ordered_bed_rest() -> Result<OrderedBedRest, InterfaceUnavailable> {
    // SAFETY: the separately named v1 table includes both operations.
    unsafe { crate::require_interface(abi::ORDERED_BED_REST, 1) }.map(OrderedBedRest)
}

/// A policy is selected by type at registration; its function address is never compared.
pub trait OrderedBedPolicy: 'static {
    /// Decide for this actual mob now. The engine can ask again while it rests.
    fn permits(world: World<'_>, mob: Entity<'_>) -> bool;
}

unsafe extern "C" fn ordered_bed_permit<P: OrderedBedPolicy>(
    world: abi::WorldRef,
    mob: abi::EntityRef,
) -> bool {
    guard("ordered bed rest", false, || {
        if world.is_null() || mob.is_null() {
            return false;
        }
        let (Some(world), Some(mob)) = (World::borrowed(world), Entity::borrowed(mob)) else {
            return false;
        };
        P::permits(world, mob)
    })
}

impl OrderedBedRest {
    /// Register a read-only policy for a kind defined during this package's registration.
    /// Each kind may use its own policy type without sharing a callback slot.
    pub fn register<P: OrderedBedPolicy>(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and kind are live; this policy's trampoline stays in the module.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, s(kind), ordered_bed_permit::<P>)
        })
    }

    /// The registered owner revalidates this specific mob both now and throughout rest.
    pub fn start(self, mob: Entity<'_>, bed: abi::Pos) -> bool {
        // SAFETY: the entity handle is borrowed for this call.
        unsafe { (self.0.start)(mob.raw(), bed) }
    }
}

#[cfg(test)]
mod ordered_bed_registration_tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Policy<const ALLOW: bool>;
    impl<const ALLOW: bool> OrderedBedPolicy for Policy<ALLOW> {
        fn permits(_: World<'_>, _: Entity<'_>) -> bool {
            ALLOW
        }
    }

    type Registered = BTreeMap<String, abi::OrderedBedPermit>;
    unsafe extern "C" fn register(
        reg: abi::Reg,
        kind: abi::Str,
        callback: abi::OrderedBedPermit,
    ) -> i32 {
        // SAFETY: this test supplies its live, exclusively accessible map and a borrowed kind.
        let (registered, kind) = unsafe { (&mut *reg.cast::<Registered>(), kind.str()) };
        if registered.contains_key(kind) {
            return abi::code::DUPLICATE_ID;
        }
        registered.insert(kind.to_owned(), callback);
        abi::code::OK
    }
    unsafe extern "C" fn start(_: abi::EntityRef, _: abi::Pos) -> bool {
        false
    }
    static TABLE: abi::OrderedBedRestV1 = abi::OrderedBedRestV1 {
        size: size_of::<abi::OrderedBedRestV1>(),
        register,
        start,
    };

    #[test]
    fn different_policy_types_can_register_without_sharing_a_slot() {
        let mut map = Registered::new();
        let mut reg = Registry {
            reg: std::ptr::from_mut(&mut map).cast(),
            _call: std::marker::PhantomData,
        };
        let rest = OrderedBedRest(&TABLE);
        rest.register::<Policy<true>>(&mut reg, "test:first")
            .unwrap();
        rest.register::<Policy<false>>(&mut reg, "test:second")
            .unwrap();
        rest.register::<Policy<true>>(&mut reg, "test:third")
            .unwrap();
        assert!(matches!(
            rest.register::<Policy<false>>(&mut reg, "test:first"),
            Err(RegistrationError::DuplicateId)
        ));
        assert_eq!(map.len(), 3);
        for callback in map.values() {
            // SAFETY: nulls exercise the explicitly rejected missing-handle path.
            assert!(!unsafe { callback(std::ptr::null(), std::ptr::null()) });
        }
    }
}

#[derive(Clone, Copy)]
pub struct PackAnimal(&'static abi::PackAnimalV1);

pub fn require_pack_animal_state() -> Result<PackAnimal, InterfaceUnavailable> {
    // SAFETY: this is the complete separately named v1 table.
    unsafe { crate::require_interface(abi::PACK_ANIMAL, 1) }.map(PackAnimal)
}

impl PackAnimal {
    /// State at the time of this call; None for entities that cannot carry a chest.
    pub fn has_chest(self, animal: Entity<'_>) -> Option<bool> {
        // SAFETY: the entity is borrowed only for this synchronous read.
        match unsafe { (self.0.chest_state)(animal.raw()) } {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct GroundSteering(&'static abi::MobSteeringV3);

pub fn require_ground_steering() -> Result<GroundSteering, InterfaceUnavailable> {
    // SAFETY: v3 identifies this independent table.
    unsafe { crate::require_interface(abi::MOB_STEERING, 3) }.map(GroundSteering)
}

impl GroundSteering {
    /// Restore ordinary move control, attribute gravity and living travel on spawn and load.
    pub fn register(self, reg: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
        // SAFETY: the registration and kind are borrowed until the call returns.
        RegistrationError::from_code(unsafe { (self.0.ground)(reg.reg, s(kind)) })
    }
}

#[derive(Clone, Copy)]
pub struct AquaticSteering(&'static abi::MobSteeringV2);

pub fn require_aquatic_steering() -> Result<AquaticSteering, InterfaceUnavailable> {
    // SAFETY: v2 identifies this independent table.
    unsafe { crate::require_interface(abi::MOB_STEERING, 2) }.map(AquaticSteering)
}

impl AquaticSteering {
    /// Install the same aquatic controller on every spawn and load, before goals run.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        speed: f32,
        yaw_limit: f32,
        lava: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and kind are borrowed until the call returns.
        RegistrationError::from_code(unsafe {
            (self.0.aquatic)(reg.reg, s(kind), speed, yaw_limit, lava)
        })
    }
}

#[derive(Clone, Copy)]
pub struct MobSteering(&'static abi::MobSteeringV1);

pub fn require_steering() -> Result<MobSteering, InterfaceUnavailable> {
    // SAFETY: v1 identifies this complete table.
    unsafe { crate::require_interface(abi::MOB_STEERING, 1) }.map(MobSteering)
}

impl MobSteering {
    /// Install a fresh native SmoothSwimmingMoveControl on each spawn and reload.
    pub fn smooth_swimming(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        control: SmoothSwimming,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and kind are live until the call returns.
        RegistrationError::from_code(unsafe { (self.0.smooth_swimming)(reg.reg, s(kind), control) })
    }

    /// Apply Mob.setSpeed to a registered mob, including its forward travel input.
    pub fn set_speed(self, mob: Entity<'_>, speed: f32) -> bool {
        // SAFETY: the entity is borrowed for this call.
        unsafe { (self.0.set_speed)(mob.raw(), speed) }
    }
}

/// Native goals staged by species, including mobs restored from disk.
#[derive(Clone, Copy)]
pub struct MobGoals(&'static abi::MobGoalsV1);

pub fn require_goals() -> Result<MobGoals, InterfaceUnavailable> {
    // SAFETY: the table and its complete layout are identified by this name and version.
    unsafe { crate::require_interface(abi::MOB_GOALS, 1) }.map(MobGoals)
}

#[derive(Clone, Copy)]
pub enum NativeGoal<'a> {
    Swim,
    TryFindWater,
    SitWhenOrderedTo,
    FollowOwner {
        speed: f64,
        start: f32,
        stop: f32,
    },
    LeapAtTarget {
        motion: f32,
    },
    MeleeAttack {
        speed: f64,
        long_memory: bool,
    },
    Beg {
        range: f32,
    },
    LookAt {
        target: &'a str,
        range: f32,
    },
    LookAround,
    OwnerHurtByTarget,
    OwnerHurtTarget,
    Revenge {
        alert_others: bool,
    },
    /// Native retaliation alerts idle members of these logical species, not the carrier.
    FamilyRevenge {
        members: &'a [&'a str],
    },
    /// An empty target matches all mob types, excluding players.
    UntamedTarget {
        target: &'a str,
        check_visibility: bool,
    },
}

impl MobGoals {
    pub fn add(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        priority: u8,
        goal: NativeGoal<'_>,
    ) -> Result<(), RegistrationError> {
        use native_goal_kind as id;
        let mut def = abi::NativeGoalDefinition {
            goal: 0,
            priority,
            option: false,
            speed: 0.,
            distance: 0.,
            stop_distance: 0.,
            target: abi::Str::EMPTY,
        };
        let family;
        def.goal = match goal {
            NativeGoal::Swim => id::SWIM,
            NativeGoal::TryFindWater => id::TRY_FIND_WATER,
            NativeGoal::SitWhenOrderedTo => id::SIT_WHEN_ORDERED_TO,
            NativeGoal::FollowOwner { speed, start, stop } => {
                def.speed = speed;
                def.distance = start;
                def.stop_distance = stop;
                id::FOLLOW_OWNER
            }
            NativeGoal::LeapAtTarget { motion } => {
                def.distance = motion;
                id::LEAP_AT_TARGET
            }
            NativeGoal::MeleeAttack { speed, long_memory } => {
                def.speed = speed;
                def.option = long_memory;
                id::MELEE_ATTACK
            }
            NativeGoal::Beg { range } => {
                def.distance = range;
                id::BEG
            }
            NativeGoal::LookAt { target, range } => {
                def.target = s(target);
                def.distance = range;
                id::LOOK_AT_ENTITY
            }
            NativeGoal::LookAround => id::LOOK_AROUND,
            NativeGoal::OwnerHurtByTarget => id::OWNER_HURT_BY_TARGET,
            NativeGoal::OwnerHurtTarget => id::OWNER_HURT_TARGET,
            NativeGoal::Revenge { alert_others } => {
                def.option = alert_others;
                id::REVENGE
            }
            NativeGoal::FamilyRevenge { members } => {
                if !(2..=8).contains(&members.len())
                    || members
                        .iter()
                        .any(|member| member.len() > 256 || member.contains(','))
                {
                    return Err(RegistrationError::InvalidDefinition);
                }
                family = members.join(",");
                def.target = s(&family);
                id::FAMILY_REVENGE
            }
            NativeGoal::UntamedTarget {
                target,
                check_visibility,
            } => {
                def.target = s(target);
                def.option = check_visibility;
                id::UNTAMED_TARGET
            }
        };
        // SAFETY: both strings, the definition and the registry are borrowed for the call.
        RegistrationError::from_code(unsafe { (self.0.add)(reg.reg, s(kind), &raw const def) })
    }
}

/// Native target searches and random strolls with explicit intervals.
#[derive(Clone, Copy)]
pub struct TimedGoals(&'static abi::MobGoalsV2);

pub fn require_timed_goals() -> Result<TimedGoals, InterfaceUnavailable> {
    // SAFETY: v2 identifies the separate, complete timed goal table.
    unsafe { crate::require_interface(abi::MOB_GOALS, 2) }.map(TimedGoals)
}

pub struct NearestTarget<'a> {
    /// Exact vanilla living type. Logical mobs using that carrier are excluded.
    pub target: &'a str,
    /// Reciprocal search chance in game ticks. Zero checks every selector pass.
    pub check_interval: u16,
    pub check_visibility: bool,
    pub check_can_navigate: bool,
}

impl TimedGoals {
    pub fn add_target(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        priority: u8,
        goal: NearestTarget<'_>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and both IDs are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.add_target)(
                reg.reg,
                s(kind),
                priority,
                s(goal.target),
                goal.check_interval,
                goal.check_visibility,
                goal.check_can_navigate,
            )
        })
    }

    /// Install a random stroll at the release's speed and positive interval in game ticks.
    pub fn add_stroll(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        priority: u8,
        speed: f64,
        interval: i32,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the species ID and registration are borrowed for this call.
        RegistrationError::from_code(unsafe {
            (self.0.add_stroll)(reg.reg, s(kind), priority, speed, interval)
        })
    }
}

/// Global pre-commit attack target filter for native and mod mobs.
#[derive(Clone, Copy)]
pub struct TargetVeto(InterfacePrefix<abi::MobTargetVetoV1>);

pub type TargetVetoHandler = fn(World<'_>, Entity<'_>, Entity<'_>, u32) -> bool;
static TARGET_VETO: OnceLock<TargetVetoHandler> = OnceLock::new();
static ACTIVE_TARGET_FILTER: OnceLock<TargetVetoHandler> = OnceLock::new();

pub fn require_target_veto() -> Result<TargetVeto, InterfaceUnavailable> {
    // SAFETY: the named version identifies the table; only the original prefix is required.
    unsafe {
        InterfacePrefix::require(
            abi::MOB_TARGET_VETO,
            1,
            std::mem::offset_of!(abi::MobTargetVetoV1, register_active_filter),
        )
    }
    .map(TargetVeto)
}

unsafe extern "C" fn target_veto(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    candidate: abi::EntityRef,
    reason: u32,
) -> bool {
    guard("mob target veto", true, || {
        let (Some(handler), Some(world), Some(mob), Some(candidate)) = (
            TARGET_VETO.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
            Entity::borrowed(candidate),
        ) else {
            return true;
        };
        handler(world, mob, candidate, reason)
    })
}

impl TargetVeto {
    /// Register one read-only filter. Return false to deny a new target; clears are not filtered.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        handler: TargetVetoHandler,
    ) -> Result<(), RegistrationError> {
        TARGET_VETO
            .set(handler)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration is borrowed and the trampoline is process-lifetime.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).register).read())(reg.reg, target_veto)
        })
    }

    pub fn require_active_filter(self) -> Result<Self, InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::MobTargetVetoV1,
                register_active_filter
            ))
            .map(|_| self)
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_target_veto.register_active_filter",
                version: 1,
            })
    }

    /// Deny a candidate before nearest-target selection or end the running proactive goal.
    /// Register the same dispatcher for each participating species in this mod.
    pub fn register_active_filter(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: TargetVetoHandler,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn dispatch(
            world: abi::WorldRef,
            mob: abi::EntityRef,
            candidate: abi::EntityRef,
            reason: u32,
        ) -> bool {
            guard("active target filter", true, || {
                let (Some(handler), Some(world), Some(mob), Some(candidate)) = (
                    ACTIVE_TARGET_FILTER.get(),
                    World::borrowed(world),
                    Entity::borrowed(mob),
                    Entity::borrowed(candidate),
                ) else {
                    return true;
                };
                handler(world, mob, candidate, reason)
            })
        }
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::MobTargetVetoV1,
                register_active_filter
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*ACTIVE_TARGET_FILTER.get_or_init(|| handler), handler) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: registration is borrowed and the field's presence was checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_active_filter).read())(reg.reg, s(kind), dispatch)
        })
    }
}

/// Native carrier goals and committed attack targets.
#[derive(Clone, Copy)]
pub struct GoalControl(&'static abi::MobGoalControlV1);

pub type TargetChangedHandler = fn(World<'_>, Entity<'_>, Option<i32>, Option<i32>);
static TARGET_CHANGED: OnceLock<TargetChangedHandler> = OnceLock::new();

unsafe extern "C" fn target_changed(world: abi::WorldRef, mob: abi::EntityRef, old: i32, new: i32) {
    guard("target changed", (), || {
        if let (Some(handler), Some(world), Some(mob)) = (
            TARGET_CHANGED.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) {
            handler(
                world,
                mob,
                (old >= 0).then_some(old),
                (new >= 0).then_some(new),
            );
        }
    });
}

/// Require the appended host goal-control table without reading past older hosts.
pub fn require_goal_control() -> Result<GoalControl, InterfaceUnavailable> {
    let unavailable = InterfaceUnavailable {
        name: "moddedmc:mob_goal_control",
        version: 1,
    };
    let host = crate::HOST.load(std::sync::atomic::Ordering::Acquire);
    if host.is_null() {
        return Err(unavailable);
    }
    // SAFETY: the size field is part of every supported host prefix.
    if unsafe { (&raw const (*host).size).read() }
        < std::mem::offset_of!(abi::HostApi, mob_goal_control) + std::mem::size_of::<usize>()
    {
        return Err(unavailable);
    }
    // SAFETY: the size check includes the appended pointer; it is process-lifetime.
    let ptr = unsafe { (&raw const (*host).mob_goal_control).read() };
    if ptr.is_null()
        || unsafe { ptr.cast::<usize>().read() } < std::mem::size_of::<abi::MobGoalControlV1>()
    {
        return Err(unavailable);
    }
    // SAFETY: the checked table contains every field and is immutable.
    Ok(GoalControl(unsafe { &*ptr }))
}

impl GoalControl {
    /// Add the native class at the specified priority. Speed is used for movement goals;
    /// target_type is used for ACTIVE_TARGET and LOOK_AT_ENTITY (where speed is the look range).
    pub fn add(
        self,
        mob: Entity<'_>,
        kind: u32,
        priority: u8,
        speed: f64,
        target_type: &str,
    ) -> bool {
        // SAFETY: the entity and string are borrowed for the call.
        unsafe { (self.0.add)(mob.raw(), kind, priority, speed, s(target_type)) }
    }

    /// Remove native registrations of one class, optionally restricted to one priority.
    pub fn remove(self, mob: Entity<'_>, kind: u32, priority: Option<u8>) -> usize {
        // SAFETY: the entity is borrowed for the call.
        unsafe { (self.0.remove)(mob.raw(), kind, priority.map_or(-1, i32::from)) }
    }

    /// Clear native goals in the selected selector, keeping mod callback goals.
    pub fn clear(self, mob: Entity<'_>, targets: bool) -> usize {
        // SAFETY: the entity is borrowed for the call.
        unsafe { (self.0.clear)(mob.raw(), targets) }
    }

    pub fn set_target(self, world: World<'_>, mob: Entity<'_>, target: Option<i32>) -> bool {
        // SAFETY: the world and entity are borrowed for the call.
        unsafe { (self.0.set_target)(world.raw(), mob.raw(), target.unwrap_or(-1)) }
    }

    pub fn target(self, mob: Entity<'_>) -> Option<i32> {
        // SAFETY: the entity is borrowed for the call.
        let id = unsafe { (self.0.target)(mob.raw()) };
        (id >= 0).then_some(id)
    }

    /// Native combat predicates for a loaded entity; zero when no candidate exists.
    pub fn target_predicates(self, mob: Entity<'_>, target: i32) -> u32 {
        // SAFETY: the mob is borrowed for the call.
        unsafe { (self.0.target_predicates)(mob.raw(), target) }
    }

    pub fn on_target_changed(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
    ) -> Result<(), RegistrationError> {
        if TARGET_CHANGED.get().is_none() {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and the kind are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.on_target_changed)(reg.reg, s(kind), target_changed)
        })
    }
}

/// Answers a goal phase (`goal_phase`) for one mob; the answer counts for `CAN_START` and
/// `CONTINUE`. `key` is the goal's.
pub type GoalHandler = fn(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool;

/// Hears a hit a mob is about to take: the damage type id and the amount before armour. False
/// cancels it.
pub type HurtHandler =
    fn(world: World<'_>, mob: Entity<'_>, damage_type: &str, amount: f32) -> bool;

/// Adjusts a hit after mitigation. Lethal includes absorption.
pub type HurtFinalHandler = fn(
    world: World<'_>,
    mob: Entity<'_>,
    damage_type: &str,
    amount: f32,
    lethal: bool,
    absorption: f32,
) -> f32;

/// Calls appended to `moddedmc:mob_ai` v1 after its first release.
#[derive(Clone, Copy)]
pub enum MobAiExtension {
    /// `on_hurt`, `last_hurt_by` and `attack`.
    Combat,
    /// `damage_source`.
    DamageSource,
    /// `on_hurt_final`.
    HurtFinal,
    Heal,
    ArmorWear,
    VanillaTempt,
    NavigationGoals,
    RandomSwimming,
    /// Add goals to native mobs and use their movement, aggression and sensing.
    VanillaGoals,
    MountedMobControl,
    NavigationQueries,
    ImmediateTargetGoal,
    NavigatorSelection,
    BoundedRoutes,
    RandomGroundPosition,
    RandomGroundAway,
    ActiveWoodenDoor,
    RuntimeNavigator,
    AquaticControl,
    FlightAndClimbing,
    DirectionalSensing,
}

#[derive(Clone, Copy)]
pub struct MobAi(InterfacePrefix<abi::MobAiV1>);

/// A goal every mob of a mod mob type gets.
pub struct Goal<'a> {
    pub kind: &'a str,
    pub key: u64,
    /// Lower runs first.
    pub priority: u32,
    /// `goal_control` bits.
    pub controls: u32,
}

/// Native flee goal installed on a vanilla mob type for a logical mod species.
pub struct VanillaAvoid<'a> {
    pub kind: &'a str,
    pub avoid_kind: &'a str,
    pub priority: u8,
    pub target_selector: bool,
    pub distance: f64,
    pub slow_speed: f64,
    pub fast_speed: f64,
}

/// Native nearest-target goal on a vanilla mob, restricted to a logical mod species.
pub struct VanillaTarget<'a> {
    pub kind: &'a str,
    pub target_kind: &'a str,
    /// Reciprocal search chance in ticks. Zero searches whenever the selector runs.
    pub check_interval: u16,
    pub priority: u8,
    pub check_visibility: bool,
    pub check_can_navigate: bool,
    pub untamed_only: bool,
}

static HANDLER: OnceLock<GoalHandler> = OnceLock::new();
static HURT: OnceLock<HurtHandler> = OnceLock::new();
static HURT_FINAL: OnceLock<HurtFinalHandler> = OnceLock::new();
type HealHandler = fn(World<'_>, Entity<'_>, f32) -> bool;
static HEAL: OnceLock<HealHandler> = OnceLock::new();
type ArmorWearHandler = fn(World<'_>, Entity<'_>, &str, f32);
static ARMOR_WEAR: OnceLock<ArmorWearHandler> = OnceLock::new();

unsafe extern "C" fn armor_wear(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    kind: abi::Str,
    amount: f32,
) {
    guard("armor wear", (), || {
        if let (Some(handler), Some(world), Some(mob)) = (
            ARMOR_WEAR.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) {
            // SAFETY: the host borrows the damage type for this call.
            handler(world, mob, unsafe { kind.str() }, amount);
        }
    });
}

unsafe extern "C" fn heal(world: abi::WorldRef, mob: abi::EntityRef, amount: f32) -> bool {
    guard("mob heal", true, || {
        match (HEAL.get(), World::borrowed(world), Entity::borrowed(mob)) {
            (Some(handler), Some(world), Some(mob)) => handler(world, mob, amount),
            _ => true,
        }
    })
}

pub fn require() -> Result<MobAi, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:mob_ai v1; appended fields are read
    // only after require_extension checks the size.
    unsafe { InterfacePrefix::require(abi::MOB_AI, 1, abi::MOB_AI_V1_BASE_SIZE) }.map(MobAi)
}

unsafe extern "C" fn hurt(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    damage_type: abi::Str,
    amount: f32,
) -> bool {
    guard("mob hurt", true, || {
        let (Some(handler), Some(world), Some(mob)) =
            (HURT.get(), World::borrowed(world), Entity::borrowed(mob))
        else {
            return true;
        };
        // SAFETY: the host borrows the id for this call.
        handler(world, mob, unsafe { damage_type.str() }, amount)
    })
}

unsafe extern "C" fn hurt_final(
    world: abi::WorldRef,
    mob: abi::EntityRef,
    damage_type: abi::Str,
    amount: f32,
    lethal: bool,
    absorption: f32,
) -> f32 {
    guard("mob hurt final", amount, || {
        let (Some(handler), Some(world), Some(mob)) = (
            HURT_FINAL.get(),
            World::borrowed(world),
            Entity::borrowed(mob),
        ) else {
            return amount;
        };
        // SAFETY: the host borrows the id for this call.
        handler(
            world,
            mob,
            unsafe { damage_type.str() },
            amount,
            lethal,
            absorption,
        )
    })
}

unsafe extern "C" fn goal(phase: u32, key: u64, world: abi::WorldRef, mob: abi::EntityRef) -> bool {
    guard("mob goal", false, || {
        let (Some(handler), Some(world), Some(mob)) =
            (HANDLER.get(), World::borrowed(world), Entity::borrowed(mob))
        else {
            return false;
        };
        handler(phase, key, world, mob)
    })
}

impl MobAi {
    pub fn require_request_jump(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobAiV1, request_jump))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_ai.request_jump",
                version: 1,
            })
            .map(|_| ())
    }

    pub fn request_jump(self, mob: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, request_jump))
        else {
            return false;
        };
        // SAFETY: the table field is size checked and the mob is borrowed.
        unsafe { ((&raw const (*api).request_jump).read())(mob.raw()) }
    }

    pub fn require_pack_animal(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobAiV1, prepare_pack_animal))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_ai.prepare_pack_animal",
                version: 1,
            })
            .map(|_| ())
    }

    /// Stock and leash a newly spawned adult horse, mule, or llama.
    pub fn prepare_pack_animal(self, mob: Entity<'_>, holder: i32, stacks: &[Vec<u8>]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, prepare_pack_animal))
        else {
            return false;
        };
        let stacks: Vec<_> = stacks.iter().map(|stack| abi::Str::new(stack)).collect();
        // SAFETY: the table field is size checked; the mob and stack bytes are borrowed.
        unsafe {
            ((&raw const (*api).prepare_pack_animal).read())(
                mob.raw(),
                holder,
                stacks.as_ptr(),
                stacks.len(),
            )
        }
    }

    pub fn require_idle_ticks(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobAiV1, idle_ticks))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_ai.idle_ticks",
                version: 1,
            })
            .map(|_| ())
    }

    /// Elapsed native no-action ticks for a mob.
    pub fn idle_ticks(self, mob: Entity<'_>) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, idle_ticks))?;
        // SAFETY: the live mob is borrowed for the call.
        let ticks = unsafe { ((&raw const (*api).idle_ticks).read())(mob.raw()) };
        (ticks >= 0).then_some(ticks)
    }

    pub fn require_land_teleport_clear(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobAiV1, land_teleport_clear))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_ai.land_teleport_clear",
                version: 1,
            })
    }

    /// A loaded walkable ground node with room for the mob's live bounds.
    pub fn land_teleport_clear(self, mob: Entity<'_>, pos: crate::Pos) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, land_teleport_clear))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the mob is borrowed.
        unsafe { ((&raw const (*api).land_teleport_clear).read())(mob.raw(), pos) }
    }

    /// Native walk-target preference at a loaded block, if the entity is a mob.
    pub fn walk_target_value(self, mob: Entity<'_>, pos: crate::Pos) -> Option<f32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, walk_target_value))?;
        // SAFETY: the appended slot is present and the mob is borrowed for the call.
        let score = unsafe { ((&raw const (*api).walk_target_value).read())(mob.raw(), pos) };
        score.is_finite().then_some(score)
    }

    /// Set the native movement controller's wanted position and speed modifier.
    pub fn move_control_target(self, mob: Entity<'_>, to: [f64; 3], speed: f64) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, move_control_target))
        else {
            return false;
        };
        // SAFETY: the appended slot is present and the mob is borrowed for the call.
        unsafe { ((&raw const (*api).move_control_target).read())(mob.raw(), abi::Vec3(to), speed) }
    }

    pub fn require_native_panic_state(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobAiV1, sample_land_pos))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_ai.native_panic_state",
                version: 1,
            })
    }

    pub fn sample_land_pos(
        self,
        mob: Entity<'_>,
        horizontal: i32,
        vertical: i32,
        away: Option<[f64; 3]>,
    ) -> Option<[f64; 3]> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, sample_land_pos))?;
        let mut output = abi::Vec3::default();
        // SAFETY: the field is present and the mob and output are borrowed through the call.
        unsafe {
            ((&raw const (*api).sample_land_pos).read())(
                mob.raw(),
                horizontal,
                vertical,
                abi::Vec3(away.unwrap_or_default()),
                away.is_some(),
                &raw mut output,
            )
        }
        .then_some(output.0)
    }

    pub fn remember_attacker(self, mob: Entity<'_>, attacker: Option<i32>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, remember_attacker))
        else {
            return false;
        };
        // SAFETY: the field is present and the mob is borrowed through the call.
        unsafe { ((&raw const (*api).remember_attacker).read())(mob.raw(), attacker.unwrap_or(-1)) }
    }

    pub fn set_sprinting(self, mob: Entity<'_>, sprinting: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, set_sprinting))
        else {
            return false;
        };
        // SAFETY: the field is present and the mob is borrowed through the call.
        unsafe { ((&raw const (*api).set_sprinting).read())(mob.raw(), sprinting) }
    }
    pub fn require_extension(self, extension: MobAiExtension) -> Result<(), InterfaceUnavailable> {
        let (end, name) = match extension {
            MobAiExtension::Combat => (
                std::mem::offset_of!(abi::MobAiV1, attack),
                "moddedmc:mob_ai.combat",
            ),
            MobAiExtension::DamageSource => (
                std::mem::offset_of!(abi::MobAiV1, damage_source),
                "moddedmc:mob_ai.damage_source",
            ),
            MobAiExtension::HurtFinal => (
                std::mem::offset_of!(abi::MobAiV1, on_hurt_final),
                "moddedmc:mob_ai.hurt_final",
            ),
            MobAiExtension::Heal => (
                std::mem::offset_of!(abi::MobAiV1, on_heal),
                "moddedmc:mob_ai.on_heal",
            ),
            MobAiExtension::ArmorWear => (
                std::mem::offset_of!(abi::MobAiV1, on_armor_wear),
                "moddedmc:mob_ai.on_armor_wear",
            ),
            MobAiExtension::VanillaTempt => (
                std::mem::offset_of!(abi::MobAiV1, add_vanilla_tempt),
                "moddedmc:mob_ai.add_vanilla_tempt",
            ),
            MobAiExtension::NavigationGoals => (
                std::mem::offset_of!(abi::MobAiV1, add_navigation_goal),
                "moddedmc:mob_ai.add_navigation_goal",
            ),
            MobAiExtension::RandomSwimming => (
                std::mem::offset_of!(abi::MobAiV1, add_random_swimming),
                "moddedmc:mob_ai.add_random_swimming",
            ),
            MobAiExtension::VanillaGoals => (
                std::mem::offset_of!(abi::MobAiV1, can_see),
                "moddedmc:mob_ai.vanilla_goals",
            ),
            MobAiExtension::MountedMobControl => (
                std::mem::offset_of!(abi::MobAiV1, prepare_horse),
                "moddedmc:mob_ai.mounted_mob_control",
            ),
            MobAiExtension::NavigationQueries => (
                std::mem::offset_of!(abi::MobAiV1, navigation_reaches),
                "moddedmc:mob_ai.navigation_queries",
            ),
            MobAiExtension::ImmediateTargetGoal => (
                std::mem::offset_of!(abi::MobAiV1, start_target_goal),
                "moddedmc:mob_ai.start_target_goal",
            ),
            MobAiExtension::NavigatorSelection => (
                std::mem::offset_of!(abi::MobAiV1, configure_navigator),
                "moddedmc:mob_ai.navigator_selection",
            ),
            MobAiExtension::BoundedRoutes => (
                std::mem::offset_of!(abi::MobAiV1, follow_navigation_route),
                "moddedmc:mob_ai.bounded_routes",
            ),
            MobAiExtension::ActiveWoodenDoor => (
                std::mem::offset_of!(abi::MobAiV1, active_wooden_door),
                "moddedmc:mob_ai.active_wooden_door",
            ),
            MobAiExtension::RandomGroundAway => (
                std::mem::offset_of!(abi::MobAiV1, random_ground_away),
                "moddedmc:mob_ai.random_ground_away",
            ),
            MobAiExtension::RandomGroundPosition => (
                std::mem::offset_of!(abi::MobAiV1, random_ground_position),
                "moddedmc:mob_ai.random_ground_position",
            ),
            MobAiExtension::RuntimeNavigator => (
                std::mem::offset_of!(abi::MobAiV1, navigation_waypoint),
                "moddedmc:mob_ai.runtime_navigator",
            ),
            MobAiExtension::AquaticControl => (
                std::mem::offset_of!(abi::MobAiV1, set_aquatic_control),
                "moddedmc:mob_ai.aquatic_control",
            ),
            MobAiExtension::FlightAndClimbing => (
                std::mem::offset_of!(abi::MobAiV1, set_climbing),
                "moddedmc:mob_ai.flight_and_climbing",
            ),
            MobAiExtension::DirectionalSensing => (
                std::mem::offset_of!(abi::MobAiV1, eye_visibility),
                "moddedmc:mob_ai.directional_sensing",
            ),
        };
        if self.0.size >= end + size_of::<usize>() {
            Ok(())
        } else {
            Err(InterfaceUnavailable { name, version: 1 })
        }
    }

    /// Hear every hit mobs of `kind` are about to take. A mod has one handler: the first one
    /// passed serves every kind. Needs `MobAiExtension::Combat`.
    /// Register pre-mitigation damage behavior for a mod mob or
    /// `minecraft:player` on hosts with player hurt callbacks.
    pub fn on_hurt(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: HurtHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobAiV1, on_hurt)) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let _ = HURT.set(handler);
        // SAFETY: registration is live for the call; the size was checked by require_extension.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_hurt).read())(reg.reg, s(kind), hurt)
        })
    }

    /// Register the mod's final damage handler for this kind.
    pub fn on_hurt_final(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: HurtFinalHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, on_hurt_final))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let _ = HURT_FINAL.set(handler);
        // SAFETY: registration is live and the table prefix includes this field.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_hurt_final).read())(reg.reg, s(kind), hurt_final)
        })
    }

    pub fn on_armor_wear(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: ArmorWearHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, on_armor_wear))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !std::ptr::fn_addr_eq(*ARMOR_WEAR.get_or_init(|| handler), handler) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and kind are live; the callback is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_armor_wear).read())(reg.reg, s(kind), armor_wear)
        })
    }

    pub fn on_heal(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        handler: HealHandler,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobAiV1, on_heal)) else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if !std::ptr::fn_addr_eq(*HEAL.get_or_init(|| handler), handler) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and kind are live; the callback is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_heal).read())(reg.reg, s(kind), heal)
        })
    }

    /// Who last hurt `mob` and its tick count then (vanilla `getLastHurtByMob` and
    /// `getLastHurtByMobTimestamp`). Needs `MobAiExtension::Combat`.
    pub fn last_hurt_by(self, mob: Entity<'_>) -> Option<(i32, i32)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, last_hurt_by))?;
        let mut timestamp = 0;
        // SAFETY: the mob is live for this callback and the timestamp outlives the call.
        let id =
            unsafe { ((&raw const (*api).last_hurt_by).read())(mob.raw(), &raw mut timestamp) };
        (id >= 0).then_some((id, timestamp))
    }

    /// Clear the native last attacker before starting a new movement order.
    pub fn clear_retaliation(self, mob: Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, clear_retaliation))
        else {
            return false;
        };
        // SAFETY: the appended field is size checked and the mob is borrowed.
        unsafe { ((&raw const (*api).clear_retaliation).read())(mob.raw()) }
    }

    /// `mob` hits the loaded entity `target` for `amount` as a mob attack. Needs
    /// `MobAiExtension::Combat`.
    pub fn attack(self, world: World<'_>, mob: Entity<'_>, target: i32, amount: f32) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobAiV1, attack)) else {
            return false;
        };
        // SAFETY: the world and mob are live for this callback.
        unsafe { ((&raw const (*api).attack).read())(world.raw(), mob.raw(), target, amount) }
    }

    /// Attack with the native main-hand stack's enchantments. The caller supplies
    /// the attack's base amount and owns durability. None on an older host.
    pub fn attack_equipped(
        self,
        world: World<'_>,
        mob: Entity<'_>,
        target: i32,
        amount: f32,
    ) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, attack_equipped))?;
        // SAFETY: the field is size checked and the world and mob are borrowed.
        Some(unsafe {
            ((&raw const (*api).attack_equipped).read())(world.raw(), mob.raw(), target, amount)
        })
    }

    /// The causing and direct entity IDs in the current damage observation, incoming damage,
    /// mob hurt, final hurt or worn hurt callback.
    /// Either id may be -1. None outside those callbacks or on an older host.
    pub fn damage_source(self) -> Option<(i32, i32)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, damage_source))?;
        let (mut causing, mut direct) = (-1, -1);
        // SAFETY: both output slots are writable for the duration of the call.
        unsafe { ((&raw const (*api).damage_source).read())(&raw mut causing, &raw mut direct) }
            .then_some((causing, direct))
    }

    /// Add a native temptation goal to a vanilla or registered mob type.
    /// On logical mobs, matching priority, speed and scare settings share an ingredient list.
    /// The goal checks both hands and does not change breeding food.
    pub fn add_vanilla_tempt(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        item: &str,
        priority: u8,
        speed: f64,
        can_scare: bool,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_vanilla_tempt))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: registration and both strings are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_vanilla_tempt).read())(
                reg.reg,
                s(kind),
                s(item),
                priority,
                speed,
                can_scare,
            )
        })
    }

    /// Stage a native movement or door-interaction goal on every mob of a registered mod type.
    pub fn add_navigation_goal(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        goal: u32,
        priority: u8,
        speed: f64,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_navigation_goal))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: registration and the kind string are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_navigation_goal).read())(
                reg.reg,
                s(kind),
                goal,
                priority,
                speed,
            )
        })
    }

    /// Stage native random swimming with a positive interval in game ticks.
    /// The mob's carrier supplies its navigator and movement control.
    pub fn add_random_swimming(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        priority: u8,
        speed: f64,
        interval: i32,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_random_swimming))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: registration and the kind string are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_random_swimming).read())(
                reg.reg,
                s(kind),
                priority,
                speed,
                interval,
            )
        })
    }

    /// Set the mod's goal handler, once, before adding goals. Needs `moddedmc:entities`.
    pub fn on_goal(self, handler: GoalHandler) -> Result<(), RegistrationError> {
        HANDLER
            .set(handler)
            .map_err(|_| RegistrationError::DuplicateId)
    }

    pub fn add_goal(
        self,
        reg: &mut Registry<'_>,
        goal: &Goal<'_>,
    ) -> Result<(), RegistrationError> {
        if HANDLER.get().is_none() {
            return Err(RegistrationError::InvalidDefinition);
        }
        let def = abi::GoalDefinition {
            kind: s(goal.kind),
            key: goal.key,
            priority: goal.priority,
            controls: goal.controls,
            callback: self::goal,
        };
        // SAFETY: registration and the borrowed definition are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).add_goal).read())(reg.reg, &def)
        })
    }

    /// Add a goal to a vanilla type, taking precedence over native goals of equal priority.
    pub fn add_vanilla_goal(
        self,
        reg: &mut Registry<'_>,
        goal: &Goal<'_>,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_vanilla_goal))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        if HANDLER.get().is_none() {
            return Err(RegistrationError::InvalidDefinition);
        }
        let def = abi::GoalDefinition {
            kind: s(goal.kind),
            key: goal.key,
            priority: goal.priority,
            controls: goal.controls,
            callback: self::goal,
        };
        // SAFETY: the table field is size checked and registration and definition are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_vanilla_goal).read())(reg.reg, &def)
        })
    }

    pub fn require_vanilla_avoid(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_vanilla_avoid))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_ai.add_vanilla_avoid",
                version: 1,
            })
    }

    pub fn require_vanilla_target(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_vanilla_target))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:mob_ai.add_vanilla_target",
                version: 1,
            })
    }

    pub fn add_vanilla_target(
        self,
        reg: &mut Registry<'_>,
        goal: &VanillaTarget<'_>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_vanilla_target))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let def = abi::VanillaTargetDefinition {
            kind: s(goal.kind),
            target_kind: s(goal.target_kind),
            check_interval: goal.check_interval,
            priority: goal.priority,
            check_visibility: goal.check_visibility,
            check_can_navigate: goal.check_can_navigate,
            untamed_only: goal.untamed_only,
        };
        // SAFETY: the table field is size checked and the registration and definition are live.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_vanilla_target).read())(reg.reg, &def)
        })
    }

    pub fn add_vanilla_avoid(
        self,
        reg: &mut Registry<'_>,
        goal: &VanillaAvoid<'_>,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_vanilla_avoid))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let def = abi::VanillaAvoidDefinition {
            kind: s(goal.kind),
            avoid_kind: s(goal.avoid_kind),
            priority: goal.priority,
            target_selector: goal.target_selector,
            distance: goal.distance,
            slow_speed: goal.slow_speed,
            fast_speed: goal.fast_speed,
        };
        // SAFETY: the table field is size checked and the registration and definition are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).add_vanilla_avoid).read())(reg.reg, &def)
        })
    }

    /// Attach a callback goal to this mob only during its fresh vanilla spawn callback.
    pub fn add_spawn_goal(self, mob: Entity<'_>, goal: &Goal<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, add_spawn_goal))
        else {
            return false;
        };
        if HANDLER.get().is_none() {
            return false;
        }
        let def = abi::GoalDefinition {
            kind: s(goal.kind),
            key: goal.key,
            priority: goal.priority,
            controls: goal.controls,
            callback: self::goal,
        };
        // SAFETY: the field is size checked and the entity and definition are borrowed.
        unsafe { ((&raw const (*api).add_spawn_goal).read())(mob.raw(), &def) }
    }

    pub fn strafe(self, mob: Entity<'_>, forward: f32, sideways: f32) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobAiV1, strafe)) else {
            return false;
        };
        // SAFETY: the table field is size checked and the mob is borrowed.
        unsafe { ((&raw const (*api).strafe).read())(mob.raw(), forward, sideways) }
    }

    pub fn set_aggressive(self, mob: Entity<'_>, aggressive: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, set_aggressive))
        else {
            return false;
        };
        // SAFETY: the table field is size checked and the mob is borrowed.
        unsafe { ((&raw const (*api).set_aggressive).read())(mob.raw(), aggressive) }
    }

    pub fn can_see(self, mob: Entity<'_>, target: Entity<'_>) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::MobAiV1, can_see)) else {
            return false;
        };
        // SAFETY: the table field is size checked and both entities are borrowed.
        unsafe { ((&raw const (*api).can_see).read())(mob.raw(), target.raw()) }
    }

    /// Mobs of `kind` drop their carrier's own goals and targets.
    pub fn replace_goals(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration is live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).replace_goals).read())(reg.reg, s(kind))
        })
    }

    /// Choose the native path evaluator for this registered mob type on spawn and reload.
    /// Its carrier continues to supply movement control and travel.
    pub fn configure_navigator(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        navigator: abi::MobNavigator,
    ) -> Result<(), RegistrationError> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, configure_navigator))
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        // SAFETY: the sized table contains the function and both inputs are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).configure_navigator).read())(reg.reg, s(kind), navigator as u8)
        })
    }

    /// Replace the mob's own native navigator, discarding the old path.
    /// Use on movement-mode transitions, not on every tick.
    pub fn set_navigator(self, mob: Entity<'_>, navigator: abi::MobNavigator) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, set_navigator))
        else {
            return false;
        };
        // SAFETY: the sized table contains the callback and the entity is borrowed.
        unsafe { ((&raw const (*api).set_navigator).read())(mob.raw(), navigator as u8) }
    }

    /// Read the active native waypoint and speed modifier without replanning.
    pub fn navigation_waypoint(self, mob: Entity<'_>) -> Option<([f64; 3], f64)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, navigation_waypoint))?;
        let mut position = abi::Vec3([0.; 3]);
        let mut speed = 0.;
        // SAFETY: the sized table contains the callback and all pointers are borrowed.
        unsafe {
            ((&raw const (*api).navigation_waypoint).read())(
                mob.raw(),
                &raw mut position,
                &raw mut speed,
            )
        }
        .then_some((position.0, speed))
    }

    /// Switch a registered mob's native movement controller. A zero multiplier
    /// restores ordinary ground control; positive values select aquatic control.
    pub fn set_aquatic_control(
        self,
        mob: Entity<'_>,
        multiplier: f32,
        yaw_limit: f32,
        lava: bool,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, set_aquatic_control))
        else {
            return false;
        };
        // SAFETY: the size-checked callback borrows the entity synchronously.
        unsafe {
            ((&raw const (*api).set_aquatic_control).read())(mob.raw(), multiplier, yaw_limit, lava)
        }
    }

    /// Vanilla flight uses the turn limit and hover flag.
    pub fn set_vanilla_flight_control(self, mob: Entity<'_>, turn_limit: i32, hover: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, set_flight_control))
        else {
            return false;
        };
        // SAFETY: the checked callback borrows the entity.
        unsafe {
            ((&raw const (*api).set_flight_control).read())(mob.raw(), 0, 1., turn_limit, hover)
        }
    }

    /// Direct flight adds normalized acceleration until the native body-size arrival radius.
    pub fn set_acceleration_flight_control(
        self,
        mob: Entity<'_>,
        multiplier: f64,
        look_at_target: bool,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, set_flight_control))
        else {
            return false;
        };
        // SAFETY: the checked callback borrows the entity.
        unsafe {
            ((&raw const (*api).set_flight_control).read())(
                mob.raw(),
                1,
                multiplier,
                0,
                look_at_target,
            )
        }
    }

    pub fn move_control_has_wanted(self, mob: Entity<'_>) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, move_control_has_wanted))?;
        // SAFETY: the checked callback borrows the entity.
        match unsafe { ((&raw const (*api).move_control_has_wanted).read())(mob.raw()) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn set_climbing(self, mob: Entity<'_>, climbing: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, set_climbing))
        else {
            return false;
        };
        // SAFETY: the checked callback borrows the entity.
        unsafe { ((&raw const (*api).set_climbing).read())(mob.raw(), climbing) }
    }

    /// Search for a nonempty route of at most `query.max_nodes`, including the starting node.
    /// A partial route can qualify. Check the endpoint before following it.
    pub fn navigation_route(
        self,
        mob: Entity<'_>,
        query: abi::NavigationQuery,
    ) -> Option<abi::NavigationRoute> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, navigation_route))?;
        let mut route = abi::NavigationRoute::default();
        // SAFETY: the sized table contains the function and the output is borrowed.
        unsafe { ((&raw const (*api).navigation_route).read())(mob.raw(), query, &raw mut route) }
            .then_some(route)
    }

    /// Start a fresh bounded route only if it ends at the previously approved endpoint.
    /// A relevant terrain change ends the route rather than silently replanning it.
    pub fn follow_navigation_route(
        self,
        mob: Entity<'_>,
        query: abi::NavigationQuery,
        endpoint: [f64; 3],
        speed: f64,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, follow_navigation_route))
        else {
            return false;
        };
        // SAFETY: the sized table contains the function and the entity is borrowed.
        unsafe {
            ((&raw const (*api).follow_navigation_route).read())(
                mob.raw(),
                query,
                abi::Vec3(endpoint),
                speed,
            )
        }
    }

    /// Sample a native destination within both radii (0 through 64 blocks).
    /// Set `animal_preference` to use the ordinary animal grass and light scores.
    pub fn random_ground_position(
        self,
        mob: Entity<'_>,
        horizontal: i32,
        vertical: i32,
        animal_preference: bool,
    ) -> Option<[f64; 3]> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, random_ground_position))?;
        let mut result = abi::Vec3([0.0; 3]);
        // SAFETY: the field is size checked and the entity and output are borrowed.
        unsafe {
            ((&raw const (*api).random_ground_position).read())(
                mob.raw(),
                horizontal,
                vertical,
                animal_preference,
                &raw mut result,
            )
        }
        .then_some(result.0)
    }

    /// The mob's native away-position sampler, not an unsigned random destination
    /// filtered afterward. The result cell must already be loaded.
    pub fn random_ground_away(
        self,
        mob: Entity<'_>,
        horizontal: i32,
        vertical: i32,
        avoid: [f64; 3],
    ) -> Option<[f64; 3]> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, random_ground_away))?;
        let mut result = abi::Vec3([0.; 3]);
        // SAFETY: the table contains the appended function, and mob/output are borrowed.
        unsafe {
            ((&raw const (*table).random_ground_away).read())(
                mob.raw(),
                horizontal,
                vertical,
                abi::Vec3(avoid),
                &raw mut result,
            )
        }
        .then_some(result.0)
    }

    /// Sample the mob's native loaded ground destinations inside the half-angle
    /// looking toward the requested point, with its real path preferences.
    pub fn random_ground_toward(
        self,
        mob: Entity<'_>,
        horizontal: i32,
        vertical: i32,
        toward: [f64; 3],
        half_angle: f64,
    ) -> Option<[f64; 3]> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, random_ground_toward))?;
        let mut result = abi::Vec3([0.; 3]);
        // SAFETY: the field is size checked and both handles are borrowed.
        unsafe {
            ((&raw const (*table).random_ground_toward).read())(
                mob.raw(),
                horizontal,
                vertical,
                abi::Vec3(toward),
                half_angle,
                &raw mut result,
            )
        }
        .then_some(result.0)
    }

    /// Check native visual occlusion between two eyes in the same world. This
    /// does not imply that the observer is facing the other entity.
    pub fn eye_visibility(self, observer: Entity<'_>, other: Entity<'_>) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, eye_visibility))
        else {
            return false;
        };
        // SAFETY: the field is size checked and both entities are borrowed.
        unsafe { ((&raw const (*table).eye_visibility).read())(observer.raw(), other.raw()) }
    }

    /// Native door candidate for a registered mob on its existing, colliding ground path.
    /// Unloaded terrain, iron doors, open doors and mobs without an active route return None.
    pub fn active_wooden_door(self, mob: Entity<'_>) -> Option<crate::Pos> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, active_wooden_door))?;
        let mut result = crate::Pos { x: 0, y: 0, z: 0 };
        // SAFETY: table is size-checked, and the host borrows the mob and output only for the call.
        unsafe { ((&raw const (*api).active_wooden_door).read())(mob.raw(), &raw mut result) }
            .then_some(result)
    }

    /// Native walk-target preference and path malus. Negative malus marks unsuitable cells.
    pub fn navigation_score(
        self,
        mob: Entity<'_>,
        pos: crate::Pos,
    ) -> Option<abi::NavigationScore> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, navigation_score))?;
        let mut score = abi::NavigationScore::default();
        // SAFETY: the field is size checked and the entity and output are borrowed.
        unsafe { ((&raw const (*api).navigation_score).read())(mob.raw(), pos, &raw mut score) }
            .then_some(score)
    }

    /// Test a fresh native path without changing the current destination or path.
    /// Distance is the accepted error for an incomplete path. None means unavailable.
    pub fn navigation_reaches(
        self,
        mob: Entity<'_>,
        target: [f64; 3],
        distance: f32,
    ) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, navigation_reaches))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        match unsafe {
            ((&raw const (*api).navigation_reaches).read())(mob.raw(), abi::Vec3(target), distance)
        } {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }

    /// Path to `target` at `speed` times the movement speed.
    pub fn walk_to(self, mob: Entity<'_>, target: [f64; 3], speed: f64) -> bool {
        // SAFETY: the mob is live for this callback.
        unsafe { ((&raw const (*self.0.ptr).walk_to).read())(mob.raw(), abi::Vec3(target), speed) }
    }

    pub fn stop(self, mob: Entity<'_>) {
        // SAFETY: the mob is live for this callback.
        unsafe { ((&raw const (*self.0.ptr).stop).read())(mob.raw()) }
    }

    pub fn navigating(self, mob: Entity<'_>) -> bool {
        // SAFETY: the mob is live for this callback.
        unsafe { ((&raw const (*self.0.ptr).navigating).read())(mob.raw()) }
    }

    pub fn look_at(self, mob: Entity<'_>, position: [f64; 3]) -> bool {
        // SAFETY: the mob is live for this callback.
        unsafe { ((&raw const (*self.0.ptr).look_at).read())(mob.raw(), abi::Vec3(position)) }
    }

    /// Tame and saddle an adult horse without taking it from another owner.
    pub fn prepare_horse(self, horse: Entity<'_>, owner: Option<[u8; 16]>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, prepare_horse))
        else {
            return false;
        };
        // SAFETY: the horse is live for the callback and the extension is present.
        unsafe {
            ((&raw const (*api).prepare_horse).read())(horse.raw(), &owner.unwrap_or_default())
        }
    }

    /// Ask a registered TARGET-only goal to run CAN_START and START immediately.
    /// The selector still arbitrates priority, interruption and control ownership.
    /// False means the goal did not start, including if the selector is already executing.
    pub fn start_target_goal(self, mob: Entity<'_>, key: u64) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::MobAiV1, start_target_goal))
        else {
            return false;
        };
        // SAFETY: the field is size checked and the mob is borrowed for this call.
        unsafe { ((&raw const (*api).start_target_goal).read())(mob.raw(), key) }
    }

    /// Target the loaded entity `target`, or clear with `None`.
    pub fn set_target(self, world: World<'_>, mob: Entity<'_>, target: Option<i32>) -> bool {
        // SAFETY: the world and mob are live for this callback.
        unsafe {
            ((&raw const (*self.0.ptr).set_target).read())(
                world.raw(),
                mob.raw(),
                target.unwrap_or(-1),
            )
        }
    }

    pub fn target(self, mob: Entity<'_>) -> Option<i32> {
        // SAFETY: the mob is live for this callback.
        let id = unsafe { ((&raw const (*self.0.ptr).target).read())(mob.raw()) };
        (id >= 0).then_some(id)
    }
}
