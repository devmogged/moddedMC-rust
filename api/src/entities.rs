//! Entities touching a mod's blocks: read and change their motion, rotation and ground state.

use std::{
    ffi::c_void,
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::OnceLock,
};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
    guard,
};

pub use abi::{
    ENTITY_ALIVE, ENTITY_BLOCKING, ENTITY_FLYING, ENTITY_HANGING, ENTITY_ITEM, ENTITY_LIVING,
    ENTITY_PLAYER, ENTITY_PUSH_IGNORED, ENTITY_SNEAKING, EntityBody, EntityChange, EntityView,
    SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_ON_GROUND, SET_YAW,
};

/// Native transient movement multiplier, normally used from entity-inside callbacks.
#[derive(Clone, Copy)]
pub struct StuckMovement(&'static abi::StuckMovementV1);

pub fn require_stuck_movement() -> Result<StuckMovement, InterfaceUnavailable> {
    // SAFETY: require the whole published table.
    unsafe { crate::require_interface(abi::STUCK_MOVEMENT, 1) }.map(StuckMovement)
}

impl StuckMovement {
    /// True means a valid request reached native movement handling; vanilla entity
    /// exemptions still apply. The multiplier is consumed by the next native move.
    pub fn apply(self, entity: Entity<'_>, state: u32, multiplier: [f64; 3]) -> bool {
        // SAFETY: the entity is borrowed during the call.
        unsafe { (self.0.apply)(entity.raw(), state, abi::Vec3(multiplier)) }
    }
}

#[derive(Clone, Copy)]
pub struct DimensionTravel(&'static abi::DimensionTravelV1);

pub fn require_dimension_travel() -> Result<DimensionTravel, InterfaceUnavailable> {
    // SAFETY: require the whole published table.
    unsafe { crate::require_interface(abi::DIMENSION_TRAVEL, 1) }.map(DimensionTravel)
}

impl DimensionTravel {
    /// Submit a transfer to an exact loaded dimension. Accepted requests report
    /// success or failure asynchronously, without retaining the borrowed entity.
    pub fn teleport<F: FnOnce(bool) + Send + 'static>(
        self,
        entity: Entity<'_>,
        dimension: &str,
        position: [f64; 3],
        yaw: f32,
        pitch: f32,
        complete: F,
    ) -> bool {
        transfer_completion(complete, |ctx, done| {
            // SAFETY: the entity and dimension are borrowed for the submission only.
            unsafe {
                (self.0.teleport)(
                    entity.raw(),
                    crate::s(dimension),
                    abi::Vec3(position),
                    yaw,
                    pitch,
                    ctx,
                    done,
                )
            }
        })
    }
}

#[derive(Clone, Copy)]
pub struct PortalTravel(&'static abi::PortalTravelV1);

pub fn require_portal_travel() -> Result<PortalTravel, InterfaceUnavailable> {
    // SAFETY: require the whole published table.
    unsafe { crate::require_interface(abi::PORTAL_TRAVEL, 1) }.map(PortalTravel)
}

impl PortalTravel {
    /// Submit travel through an open portal, preserving rotation. The caller
    /// resolves the exit and filters eligible entity types before submitting.
    /// The host checks source contact and cooldown, deduplicates accepted
    /// requests until completion and keeps the destination chunk loaded for travel.
    pub fn enter<F: FnOnce(bool) + Send + 'static>(
        self,
        entity: Entity<'_>,
        world: World<'_>,
        [min, max]: [[f64; 3]; 2],
        dimension: &str,
        position: [f64; 3],
        complete: F,
    ) -> bool {
        let portal = abi::PortalContact {
            world: world.raw(),
            min: abi::Vec3(min),
            max: abi::Vec3(max),
            dimension: crate::s(dimension),
            position: abi::Vec3(position),
        };
        transfer_completion(complete, |ctx, done| {
            // SAFETY: the descriptor, source world and entity are borrowed for submission only.
            unsafe { (self.0.enter)(entity.raw(), &raw const portal, ctx, done) }
        })
    }
}

fn transfer_completion<F: FnOnce(bool) + Send + 'static>(
    complete: F,
    submit: impl FnOnce(*mut c_void, abi::ChunkCompletion) -> bool,
) -> bool {
    unsafe extern "C" fn done<F: FnOnce(bool) + Send + 'static>(ctx: *mut c_void, result: bool) {
        // SAFETY: the host returns the accepted context exactly once.
        let complete = unsafe { Box::from_raw(ctx.cast::<F>()) };
        guard("dimension teleport completion", (), || complete(result));
    }
    let ctx = Box::into_raw(Box::new(complete));
    let accepted = submit(ctx.cast(), done::<F>);
    if !accepted {
        // SAFETY: a rejected request never calls the completion.
        drop(unsafe { Box::from_raw(ctx) });
    }
    accepted
}

#[derive(Clone, Copy)]
pub struct JournaledEntityTravel(&'static abi::DimensionTravelV6);

pub fn require_journaled_entity_travel() -> Result<JournaledEntityTravel, InterfaceUnavailable> {
    // SAFETY: require the whole published table before calling its last field.
    unsafe { crate::require_interface(abi::DIMENSION_TRAVEL, 1) }.map(JournaledEntityTravel)
}

impl JournaledEntityTravel {
    /// Submit a cross-world tree move. The validation callback borrows the live
    /// root and both worlds and can only read state. Completion runs once.
    #[allow(clippy::too_many_arguments)]
    pub fn teleport<V, C>(
        self,
        entity: Entity<'_>,
        dimension: &str,
        position: [f64; 3],
        rotation: (f32, f32),
        cell: Option<crate::multi_entity_cas::Participant<'_>>,
        validate: V,
        complete: C,
    ) -> bool
    where
        V: for<'a> FnOnce(Entity<'a>, World<'a>, World<'a>) -> bool + Send + 'static,
        C: FnOnce(bool) + Send + 'static,
    {
        struct Pending<V, C> {
            validate: Option<V>,
            complete: C,
        }
        unsafe extern "C" fn check<V, C>(
            ctx: *mut c_void,
            root: abi::EntityRef,
            source: abi::WorldRef,
            destination: abi::WorldRef,
        ) -> bool
        where
            V: for<'a> FnOnce(Entity<'a>, World<'a>, World<'a>) -> bool,
        {
            guard("entity tree travel validation", false, || {
                // SAFETY: the host borrows the pending context and worlds for this call.
                let pending = unsafe { &mut *ctx.cast::<Pending<V, C>>() };
                let (Some(validate), Some(root), Some(source), Some(destination)) = (
                    pending.validate.take(),
                    Entity::borrowed(root),
                    World::borrowed(source),
                    World::borrowed(destination),
                ) else {
                    return false;
                };
                validate(root, source, destination)
            })
        }
        unsafe extern "C" fn done<V, C: FnOnce(bool)>(ctx: *mut c_void, result: bool) {
            // SAFETY: accepted requests return the owned context exactly once.
            let pending = unsafe { Box::from_raw(ctx.cast::<Pending<V, C>>()) };
            guard("entity tree travel completion", (), || {
                (pending.complete)(result)
            });
        }
        let cell = cell.map(|cell| abi::ContentEntityEdit {
            position: cell.position,
            state: cell.expected.state,
            incarnation: cell.expected.incarnation,
            expected: abi::Str::new(&cell.expected.nbt),
            replacement: abi::Str::new(cell.replacement),
        });
        let pending = Box::into_raw(Box::new(Pending {
            validate: Some(validate),
            complete,
        }));
        // SAFETY: the cell and entity are borrowed only during submission.
        let accepted = unsafe {
            (self.0.journaled_entity_tree)(
                entity.raw(),
                crate::s(dimension),
                abi::Vec3(position),
                rotation.0,
                rotation.1,
                cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                pending.cast(),
                check::<V, C>,
                done::<V, C>,
            )
        };
        if !accepted {
            // SAFETY: a rejected submission leaves the context with the caller.
            drop(unsafe { Box::from_raw(pending) });
        }
        accepted
    }
}

#[derive(Clone, Copy)]
pub struct GuardedLocalTravel(&'static abi::DimensionTravelV2);

pub fn require_guarded_local_travel() -> Result<GuardedLocalTravel, InterfaceUnavailable> {
    // SAFETY: request the entire appended table before using its new field.
    unsafe { crate::require_interface(abi::DIMENSION_TRAVEL, 1) }.map(GuardedLocalTravel)
}

impl GuardedLocalTravel {
    /// Move a player within the current world and deduct exact spendable points.
    /// The validation callback may be called after native plugins accept the teleport.
    /// It must only read live state and must never call experience APIs. A false
    /// result changes neither the player's position nor their points.
    #[allow(clippy::too_many_arguments)]
    pub fn teleport<F: FnOnce() -> bool>(
        self,
        player: &crate::Player<'_>,
        position: [f64; 3],
        yaw: f32,
        pitch: f32,
        expected_points: i32,
        cost: i32,
        validate: F,
    ) -> bool {
        let mut callback = Some(validate);
        // SAFETY: player and callback are borrowed while the synchronous request runs.
        unsafe {
            (self.0.guarded_local)(
                player.raw,
                abi::Vec3(position),
                yaw,
                pitch,
                expected_points,
                cost,
                (&raw mut callback).cast(),
                validate_travel::<F>,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct GuardedHandTravel(&'static abi::DimensionTravelV3);

pub fn require_guarded_hand_travel() -> Result<GuardedHandTravel, InterfaceUnavailable> {
    // SAFETY: request the entire appended table before using its new field.
    unsafe { crate::require_interface(abi::DIMENSION_TRAVEL, 1) }.map(GuardedHandTravel)
}

/// The current hand and its exact saved-NBT change. Empty replacement clears the hand.
pub struct TravelHandEdit<'a> {
    pub main_hand: bool,
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
}

impl GuardedHandTravel {
    /// Apply a local move, exact XP debit and held stack change in one live step.
    /// Validation runs after native teleport admission and may only read live world data.
    #[allow(clippy::too_many_arguments)]
    pub fn teleport<F: FnOnce() -> bool>(
        self,
        player: &crate::Player<'_>,
        position: [f64; 3],
        yaw: f32,
        pitch: f32,
        expected_points: i32,
        cost: i32,
        hand: TravelHandEdit<'_>,
        validate: F,
    ) -> bool {
        let edit = abi::TravelHandEdit {
            main_hand: hand.main_hand,
            expected: abi::Str::new(hand.expected),
            replacement: abi::Str::new(hand.replacement),
        };
        let mut callback = Some(validate);
        // SAFETY: player, edit and callback are borrowed for the synchronous request.
        unsafe {
            (self.0.guarded_local_hand)(
                player.raw,
                abi::Vec3(position),
                yaw,
                pitch,
                expected_points,
                cost,
                &edit,
                (&raw mut callback).cast(),
                validate_travel::<F>,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct GuardedDimensionTravel(DimensionOperation);

#[derive(Clone, Copy)]
enum DimensionOperation {
    Guarded(abi::GuardedDimensionTravelFn),
    Journaled(&'static abi::DimensionTravelV5),
    JournaledSlots(&'static abi::DimensionTravelV7),
    JournaledVitals(&'static abi::DimensionTravelV8),
    JournaledArchives(&'static abi::DimensionTravelV9),
    JournaledFollowers(&'static abi::DimensionTravelV10),
}

pub fn require_guarded_dimension_travel() -> Result<GuardedDimensionTravel, InterfaceUnavailable> {
    // SAFETY: request the entire appended table before using its new field.
    unsafe { crate::require_interface::<abi::DimensionTravelV4>(abi::DIMENSION_TRAVEL, 1) }
        .map(|table| GuardedDimensionTravel(DimensionOperation::Guarded(table.guarded_dimension)))
}

/// Require recovery-safe guarded movement across dimensions.
pub fn require_journaled_dimension_travel() -> Result<GuardedDimensionTravel, InterfaceUnavailable>
{
    // SAFETY: request the complete table containing the journaled operation.
    unsafe { crate::require_interface::<abi::DimensionTravelV5>(abi::DIMENSION_TRAVEL, 1) }
        .map(|table| GuardedDimensionTravel(DimensionOperation::Journaled(table)))
}

pub fn require_journaled_slot_travel() -> Result<GuardedDimensionTravel, InterfaceUnavailable> {
    // SAFETY: request the complete table containing the slot settlement operation.
    unsafe { crate::require_interface::<abi::DimensionTravelV7>(abi::DIMENSION_TRAVEL, 1) }
        .map(|table| GuardedDimensionTravel(DimensionOperation::JournaledSlots(table)))
}

pub fn require_journaled_vitals_travel() -> Result<GuardedDimensionTravel, InterfaceUnavailable> {
    // SAFETY: request the complete table containing the vital-cost operation.
    unsafe { crate::require_interface::<abi::DimensionTravelV8>(abi::DIMENSION_TRAVEL, 1) }
        .map(|table| GuardedDimensionTravel(DimensionOperation::JournaledVitals(table)))
}

pub fn require_journaled_archive_travel() -> Result<GuardedDimensionTravel, InterfaceUnavailable> {
    // SAFETY: request the complete appended table before using its newest operation.
    unsafe { crate::require_interface::<abi::DimensionTravelV9>(abi::DIMENSION_TRAVEL, 1) }
        .map(|table| GuardedDimensionTravel(DimensionOperation::JournaledArchives(table)))
}

/// Require guarded movement with optional non-player roots in the same journal decision.
pub fn require_journaled_follower_travel() -> Result<GuardedDimensionTravel, InterfaceUnavailable> {
    // SAFETY: request the complete appended table before using its newest operation.
    unsafe { crate::require_interface::<abi::DimensionTravelV10>(abi::DIMENSION_TRAVEL, 1) }
        .map(|table| GuardedDimensionTravel(DimensionOperation::JournaledFollowers(table)))
}

pub struct DimensionTravelRequest<'a> {
    pub dimension: &'a str,
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub expected_points: i32,
    pub cost: i32,
    pub hand: Option<TravelHandEdit<'a>>,
}

#[derive(Default)]
pub struct ArrivalParticipants<'a> {
    pub cell: Option<crate::multi_entity_cas::Participant<'a>>,
    pub archive: Option<crate::block_output::ArchiveEdit<'a>>,
    pub slots: &'a [crate::player_transactions::SlotEdit<'a>],
    pub vitals: abi::TravelVitalCosts,
    pub extra_archive: Option<crate::block_output::ArchiveEdit<'a>>,
}

impl GuardedDimensionTravel {
    /// Submit a validated cross-dimension transfer. A successful submission returns ownership
    /// of the callbacks asynchronously, with one completion for the durable-in-memory decision.
    pub fn teleport<V, C>(
        self,
        player: &crate::Player<'_>,
        request: DimensionTravelRequest<'_>,
        validate: V,
        complete: C,
    ) -> bool
    where
        V: for<'a> FnOnce(crate::Player<'a>, World<'a>, World<'a>) -> bool + Send + 'static,
        C: FnOnce(bool) + Send + 'static,
    {
        self.teleport_with_participants(
            player,
            request,
            ArrivalParticipants::default(),
            validate,
            complete,
        )
    }

    /// Submit an arrival with optional exact content-cell and saved-data edits.
    pub fn teleport_with_participants<V, C>(
        self,
        player: &crate::Player<'_>,
        request: DimensionTravelRequest<'_>,
        participants: ArrivalParticipants<'_>,
        validate: V,
        complete: C,
    ) -> bool
    where
        V: for<'a> FnOnce(crate::Player<'a>, World<'a>, World<'a>) -> bool + Send + 'static,
        C: FnOnce(bool) + Send + 'static,
    {
        self.teleport_with_followers(player, request, participants, &[], validate, complete)
    }

    /// Journal non-player roots together with the player's exact arrival.
    /// All followers must be live in the source world. Nonempty lists require a dimension change.
    pub fn teleport_with_followers<V, C>(
        self,
        player: &crate::Player<'_>,
        request: DimensionTravelRequest<'_>,
        participants: ArrivalParticipants<'_>,
        followers: &[abi::TravelFollower],
        validate: V,
        complete: C,
    ) -> bool
    where
        V: for<'a> FnOnce(crate::Player<'a>, World<'a>, World<'a>) -> bool + Send + 'static,
        C: FnOnce(bool) + Send + 'static,
    {
        let ArrivalParticipants {
            cell,
            archive,
            slots,
            vitals,
            extra_archive,
        } = participants;
        if ((cell.is_some() || archive.is_some())
            && matches!(self.0, DimensionOperation::Guarded(_)))
            || (!slots.is_empty()
                && !matches!(
                    self.0,
                    DimensionOperation::JournaledSlots(_)
                        | DimensionOperation::JournaledVitals(_)
                        | DimensionOperation::JournaledArchives(_)
                        | DimensionOperation::JournaledFollowers(_)
                ))
            || (vitals != abi::TravelVitalCosts::default()
                && !matches!(
                    self.0,
                    DimensionOperation::JournaledVitals(_)
                        | DimensionOperation::JournaledArchives(_)
                        | DimensionOperation::JournaledFollowers(_)
                ))
            || (extra_archive.is_some()
                && !matches!(
                    self.0,
                    DimensionOperation::JournaledArchives(_)
                        | DimensionOperation::JournaledFollowers(_)
                ))
            || (!followers.is_empty()
                && !matches!(self.0, DimensionOperation::JournaledFollowers(_)))
            || slots.len() > 41
            || followers.len() > abi::MAX_TRAVEL_FOLLOWERS
        {
            return false;
        }
        let slots = slots
            .iter()
            .map(|edit| abi::PlayerSlotEdit {
                slot: edit.slot,
                expected: abi::Str::new(edit.expected),
                replacement: abi::Str::new(edit.replacement),
            })
            .collect::<Vec<_>>();
        let cell = cell.map(|cell| abi::ContentEntityEdit {
            position: cell.position,
            state: cell.expected.state,
            incarnation: cell.expected.incarnation,
            expected: abi::Str::new(&cell.expected.nbt),
            replacement: abi::Str::new(cell.replacement),
        });
        let archive_entry =
            |archive: crate::block_output::ArchiveEdit<'_>| abi::OutputArchiveEdit {
                key: archive.key.0,
                expected_present: archive.expected.is_some(),
                expected: abi::Str::new(archive.expected.unwrap_or_default()),
                replacement: abi::Str::new(archive.replacement),
            };
        let archive = archive.map(archive_entry);
        let extra_archive = extra_archive.map(archive_entry);
        let participants = abi::TravelArrivalParticipants {
            cell: cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            archive: archive
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
        };
        struct Pending<V, C> {
            validate: Option<V>,
            complete: C,
        }
        unsafe extern "C" fn validate_pending<V, C>(
            ctx: *mut c_void,
            player: abi::PlayerRef,
            source: abi::WorldRef,
            destination: abi::WorldRef,
        ) -> bool
        where
            V: for<'a> FnOnce(crate::Player<'a>, World<'a>, World<'a>) -> bool + Send + 'static,
        {
            guard("dimension travel validation", false, || {
                // SAFETY: the host invokes validation once before returning the live context.
                let pending = unsafe { &mut *ctx.cast::<Pending<V, C>>() };
                let (Some(validate), Some(source), Some(destination)) = (
                    pending.validate.take(),
                    World::borrowed(source),
                    World::borrowed(destination),
                ) else {
                    return false;
                };
                crate::Player::new(player)
                    .is_some_and(|player| validate(player, source, destination))
            })
        }
        unsafe extern "C" fn finish_pending<V, C: FnOnce(bool)>(ctx: *mut c_void, result: bool) {
            // SAFETY: the accepted request returns its owned context exactly once.
            let pending = unsafe { Box::from_raw(ctx.cast::<Pending<V, C>>()) };
            guard("dimension travel completion", (), || {
                (pending.complete)(result)
            });
        }
        let edit = request.hand.map(|hand| abi::TravelHandEdit {
            main_hand: hand.main_hand,
            expected: abi::Str::new(hand.expected),
            replacement: abi::Str::new(hand.replacement),
        });
        let pending = Box::into_raw(Box::new(Pending {
            validate: Some(validate),
            complete,
        }));
        // SAFETY: the request borrows the descriptor only for submission.
        let hand = edit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        let update = abi::TravelArrivalUpdate {
            hand,
            participants: &raw const participants,
            slots: slots.as_ptr(),
            slot_count: slots.len(),
            vitals,
            extra_archive: extra_archive
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
        };
        let accepted = unsafe {
            match self.0 {
                DimensionOperation::Guarded(teleport) => teleport(
                    player.raw,
                    crate::s(request.dimension),
                    abi::Vec3(request.position),
                    request.yaw,
                    request.pitch,
                    request.expected_points,
                    request.cost,
                    hand,
                    pending.cast(),
                    validate_pending::<V, C>,
                    finish_pending::<V, C>,
                ),
                DimensionOperation::JournaledArchives(table) => (table
                    .journaled_dimension_archives)(
                    player.raw,
                    crate::s(request.dimension),
                    abi::Vec3(request.position),
                    request.yaw,
                    request.pitch,
                    request.expected_points,
                    request.cost,
                    &raw const update,
                    pending.cast(),
                    validate_pending::<V, C>,
                    finish_pending::<V, C>,
                ),
                DimensionOperation::JournaledFollowers(table) => (table
                    .journaled_dimension_followers)(
                    player.raw,
                    crate::s(request.dimension),
                    abi::Vec3(request.position),
                    request.yaw,
                    request.pitch,
                    request.expected_points,
                    request.cost,
                    &raw const update,
                    followers.as_ptr(),
                    followers.len(),
                    pending.cast(),
                    validate_pending::<V, C>,
                    finish_pending::<V, C>,
                ),
                DimensionOperation::JournaledVitals(table) => (table.journaled_dimension_vitals)(
                    player.raw,
                    crate::s(request.dimension),
                    abi::Vec3(request.position),
                    request.yaw,
                    request.pitch,
                    request.expected_points,
                    request.cost,
                    hand,
                    &raw const participants,
                    slots.as_ptr(),
                    slots.len(),
                    vitals,
                    pending.cast(),
                    validate_pending::<V, C>,
                    finish_pending::<V, C>,
                ),
                DimensionOperation::JournaledSlots(table) => (table.journaled_dimension_slots)(
                    player.raw,
                    crate::s(request.dimension),
                    abi::Vec3(request.position),
                    request.yaw,
                    request.pitch,
                    request.expected_points,
                    request.cost,
                    hand,
                    &raw const participants,
                    slots.as_ptr(),
                    slots.len(),
                    pending.cast(),
                    validate_pending::<V, C>,
                    finish_pending::<V, C>,
                ),
                DimensionOperation::Journaled(table) => (table.journaled_dimension)(
                    player.raw,
                    crate::s(request.dimension),
                    abi::Vec3(request.position),
                    request.yaw,
                    request.pitch,
                    request.expected_points,
                    request.cost,
                    hand,
                    &raw const participants,
                    pending.cast(),
                    validate_pending::<V, C>,
                    finish_pending::<V, C>,
                ),
            }
        };
        if !accepted {
            // SAFETY: a rejected request never retains or returns the context.
            drop(unsafe { Box::from_raw(pending) });
        }
        accepted
    }
}

unsafe extern "C" fn validate_travel<F: FnOnce() -> bool>(ctx: *mut c_void) -> bool {
    guard("guarded local travel", false, || {
        // SAFETY: the host invokes the borrowed callback synchronously.
        unsafe { &mut *ctx.cast::<Option<F>>() }
            .take()
            .is_some_and(|f| f())
    })
}

/// Entity functions added after the first ABI 1 release. Require the ones a mod uses in
/// `Mod::start`, so an older server skips the mod instead of running it without them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntitiesExtension {
    /// Ids, lookup by id, flags, movement, effects, step height and box queries.
    Movement,
    /// Mod data saved with the entity.
    Data,
    /// `Entity::may_build`.
    MayBuild,
    /// Carrier entities, `discard`, riding, `vehicle`, filtered box queries, and the
    /// `ENTITY_NO_PHYSICS` and `ENTITY_PASSENGER` flags.
    Carriers,
    /// Convert a borrowed player entity to a player handle.
    Player,
    /// Hurt entities with a registered damage type.
    Damage,
    /// `Entity::has_scoreboard_tag`.
    ScoreboardTags,
    /// `Entities::players`.
    Players,
    /// Attributed damage, effect removal and computed attributes.
    CombatEffects,
    /// Frozen tick reads and writes.
    Freezing,
    /// Native projectile spawning and ownership.
    Projectiles,
    /// Vanilla freeze eligibility.
    CanFreeze,
    /// The current target of a shulker bullet.
    ShulkerBulletTarget,
    /// Read player inventory item IDs and stack NBT.
    PlayerInventory,
    /// Mod-controlled fall-flying, client boost and selected hotbar slot.
    PlayerFlight,
    Attackable,
    /// Java entity events, clearing active effects, and styled entity names.
    EntityEvents,
    Senses,
    ItemDestroyed,
    MobGeometry,
    GlobalLookup,
    IncomingDamage,
    CollisionBox,
    NativeMotion,
    ProjectileIdentity,
    DamageAccepted,
    DamageLoot,
    PreviousPosition,
    DamageObserved,
    DamageRejected,
    PerceptionState,
    WaterContact,
    /// Native fractional water and lava depths.
    FluidDepths,
    ItemLoss,
    PlayerActivity,
    ItemExplosionImmunity,
    MountedTeleport,
    JournaledData,
    JournaledDiscard,
    Arthropod,
    /// Read the live entity's display name as owned text.
    DisplayName,
    OnGroundSpawnPosition,
    GroundedArrowCleanup,
    HurtCooldown,
    VillagerPoiRelease,
    BurningRaidBanner,
    Pickable,
    VerticalCollision,
    MotionTrace,
    RidingQueries,
    AnimalClass,
    EnemyClass,
    CrouchingPose,
    /// Draw from an entity's current world gameplay stream.
    WorldRandom,
    EquineControl,
    ArrowHitFeedback,
    SimulatedPlayer,
    VehicleLaunch,
    CombatRandom,
    DominantArm,
    MobCollisionControl,
    PlayerFloatingTicks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionHit {
    Miss,
    Block { pos: Pos, face: u8 },
    Entity(i32),
}

/// Most entity ids `Entities::entities_in` returns.
const MAX_QUERY: usize = 256;

#[derive(Clone, Copy)]
pub struct Entities(InterfacePrefix<abi::EntitiesV1>);

/// Copied observation of a vanilla game event; source identity survives despawn.
#[derive(Clone, Debug, PartialEq)]
pub struct GameEventObservation {
    pub kind: String,
    pub position: [f64; 3],
    pub source: Option<(i32, [u8; 16])>,
    pub flags: u32,
    pub tick: i64,
}

/// An entity, valid only during the callback that passed it.
#[derive(Clone, Copy)]
pub struct Entity<'a> {
    raw: abi::EntityRef,
    api: InterfacePrefix<abi::EntitiesV1>,
    scope: PhantomData<&'a ()>,
}

pub type Inside = fn(World<'_>, Pos, u32, Entity<'_>);

static TABLE: OnceLock<InterfacePrefix<abi::EntitiesV1>> = OnceLock::new();
static INSIDE: OnceLock<Inside> = OnceLock::new();
type ItemDestroyed = fn(World<'_>, &[u8], &str);
static ITEM_DESTROYED: OnceLock<ItemDestroyed> = OnceLock::new();
type ItemLoss = fn(World<'_>, &[u8], &str) -> bool;
static ITEM_LOSS: OnceLock<ItemLoss> = OnceLock::new();
type ItemExplosionImmunity = fn(World<'_>, &[u8]) -> bool;
static ITEM_EXPLOSION_IMMUNITY: OnceLock<ItemExplosionImmunity> = OnceLock::new();
type DamageAccepted = fn(World<'_>, Entity<'_>, &str, f32, f32, f32);
static DAMAGE_ACCEPTED: OnceLock<DamageAccepted> = OnceLock::new();
static ANY_DAMAGE_ACCEPTED: OnceLock<DamageAccepted> = OnceLock::new();
type DamageObserved = fn(World<'_>, Entity<'_>, &str, f32);
static DAMAGE_OBSERVED: OnceLock<DamageObserved> = OnceLock::new();
type HurtCooldown = fn(World<'_>, Entity<'_>, &str) -> bool;
static HURT_COOLDOWN: OnceLock<HurtCooldown> = OnceLock::new();

unsafe extern "C" fn hurt_cooldown(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    message_id: abi::Str,
) -> bool {
    guard("hurt cooldown", false, || {
        let (Some(world), Some(entity), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(entity),
            HURT_COOLDOWN.get(),
        ) else {
            return false;
        };
        // SAFETY: message ID is borrowed for this callback.
        callback(world, entity, unsafe { message_id.str() })
    })
}

unsafe extern "C" fn damage_observed(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    kind: abi::Str,
    amount: f32,
) {
    guard("damage observed", (), || {
        if let (Some(world), Some(entity), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(entity),
            DAMAGE_OBSERVED.get(),
        ) {
            // SAFETY: the host borrows the kind for this callback.
            callback(world, entity, unsafe { kind.str() }, amount);
        }
    });
}

type DamageRejected = fn(World<'_>, Entity<'_>, &str, f32);
static DAMAGE_REJECTED: OnceLock<DamageRejected> = OnceLock::new();

unsafe extern "C" fn damage_rejected(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    kind: abi::Str,
    amount: f32,
) {
    guard("damage rejected", (), || {
        if let (Some(world), Some(entity), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(entity),
            DAMAGE_REJECTED.get(),
        ) {
            // SAFETY: the host borrows the kind for this callback.
            callback(world, entity, unsafe { kind.str() }, amount);
        }
    });
}

unsafe extern "C" fn damage_accepted(
    world: abi::WorldRef,
    entity: abi::EntityRef,
    kind: abi::Str,
    amount: f32,
    health: f32,
    absorbed: f32,
) {
    guard("damage accepted", (), || {
        if let (Some(world), Some(entity), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(entity),
            DAMAGE_ACCEPTED.get(),
        ) {
            // SAFETY: the host borrows the kind for this callback.
            callback(
                world,
                entity,
                unsafe { kind.str() },
                amount,
                health,
                absorbed,
            );
        }
    });
}

unsafe extern "C" fn item_destroyed(world: abi::WorldRef, stack: abi::Str, cause: abi::Str) {
    guard("item destroyed", (), || {
        if let (Some(world), Some(callback)) = (World::borrowed(world), ITEM_DESTROYED.get()) {
            // SAFETY: both strings are borrowed for this synchronous callback.
            callback(world, unsafe { stack.bytes() }, unsafe { cause.str() });
        }
    });
}

unsafe extern "C" fn item_loss(world: abi::WorldRef, stack: abi::Str, cause: abi::Str) -> bool {
    guard("item loss", false, || {
        let (Some(world), Some(callback)) = (World::borrowed(world), ITEM_LOSS.get()) else {
            return false;
        };
        // SAFETY: both strings are borrowed for this synchronous callback.
        callback(world, unsafe { stack.bytes() }, unsafe { cause.str() })
    })
}

unsafe extern "C" fn item_explosion_immunity(world: abi::WorldRef, stack: abi::Str) -> bool {
    guard("item explosion immunity", false, || {
        let (Some(world), Some(callback)) = (World::borrowed(world), ITEM_EXPLOSION_IMMUNITY.get())
        else {
            return false;
        };
        // SAFETY: saved stack bytes are borrowed for this synchronous callback.
        callback(world, unsafe { stack.bytes() })
    })
}

pub fn require() -> Result<Entities, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:entities v1; appended fields are
    // read only after require_extension checks the size.
    let table = unsafe {
        InterfacePrefix::<abi::EntitiesV1>::require(abi::ENTITIES, 1, abi::ENTITIES_V1_BASE_SIZE)
    }?;
    let _ = TABLE.set(table);
    Ok(Entities(table))
}

unsafe extern "C" fn inside(world: abi::WorldRef, pos: Pos, state: u32, entity: abi::EntityRef) {
    guard("entity inside", (), || {
        let (Some(&api), Some(callback), Some(world)) =
            (TABLE.get(), INSIDE.get(), World::borrowed(world))
        else {
            return;
        };
        callback(
            world,
            pos,
            state,
            Entity {
                raw: entity,
                api,
                scope: PhantomData,
            },
        );
    });
}

impl Entities {
    pub fn require_opaque_data(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_opaque_data))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:entities.opaque_data",
                version: 1,
            })
    }

    pub fn require_registry_id(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::EntitiesV1, registry_id))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:entities.registry_id",
                version: 1,
            })
    }

    /// Register a global hurt cooldown policy. Returning true clears the cooldown
    /// for a living entity (including a player) before native damage mitigation.
    pub fn on_hurt_cooldown(
        self,
        reg: &mut Registry<'_>,
        callback: HurtCooldown,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, on_hurt_cooldown))
            .ok_or(RegistrationError::InvalidDefinition)?;
        HURT_COOLDOWN
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration is borrowed, and the appended field is size checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_hurt_cooldown).read())(reg.reg, hurt_cooldown)
        })
    }

    pub fn on_damage_observed(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: DamageObserved,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, on_damage_observed))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let first = DAMAGE_OBSERVED.get_or_init(|| callback);
        if !std::ptr::fn_addr_eq(*first, callback) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: registration and kind are borrowed, table prefix checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_damage_observed).read())(
                reg.reg,
                abi::Str::new(kind.as_bytes()),
                damage_observed,
            )
        })
    }

    pub fn on_damage_rejected(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: DamageRejected,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, on_damage_rejected))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let first = DAMAGE_REJECTED.get_or_init(|| callback);
        if !std::ptr::fn_addr_eq(*first, callback) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: registration and kind are borrowed, table prefix checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_damage_rejected).read())(
                reg.reg,
                abi::Str::new(kind.as_bytes()),
                damage_rejected,
            )
        })
    }

    /// Observe accepted damage to a registered mob kind or `minecraft:player`.
    pub fn on_damage_accepted(
        self,
        reg: &mut Registry<'_>,
        kind: &str,
        callback: DamageAccepted,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, on_damage_accepted))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let first = DAMAGE_ACCEPTED.get_or_init(|| callback);
        if !std::ptr::fn_addr_eq(*first, callback) {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: registration and kind are borrowed, table prefix checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_damage_accepted).read())(
                reg.reg,
                abi::Str::new(kind.as_bytes()),
                damage_accepted,
            )
        })
    }

    /// Observe accepted health damage to living entities, including native mobs and players.
    /// Requires a host that accepts the global "*" selector.
    pub fn on_any_damage_accepted(
        self,
        reg: &mut Registry<'_>,
        callback: DamageAccepted,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, on_damage_accepted))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let first = ANY_DAMAGE_ACCEPTED.get_or_init(|| callback);
        if !std::ptr::fn_addr_eq(*first, callback) {
            return Err(RegistrationError::DuplicateId);
        }
        unsafe extern "C" fn dispatch(
            world: abi::WorldRef,
            entity: abi::EntityRef,
            damage: abi::Str,
            amount: f32,
            health_damage: f32,
            absorbed_damage: f32,
        ) {
            guard("global damage accepted", (), || {
                if let (Some(world), Some(entity), Some(callback)) = (
                    World::borrowed(world),
                    Entity::borrowed(entity),
                    ANY_DAMAGE_ACCEPTED.get(),
                ) {
                    // SAFETY: the host borrows the damage ID for this call.
                    let damage = unsafe { damage.str() };
                    callback(
                        world,
                        entity,
                        damage,
                        amount,
                        health_damage,
                        absorbed_damage,
                    );
                }
            });
        }
        // SAFETY: the registration is borrowed and the field's presence was checked.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_damage_accepted).read())(reg.reg, crate::s("*"), dispatch)
        })
    }

    pub fn on_item_destroyed(
        self,
        reg: &mut Registry<'_>,
        callback: ItemDestroyed,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, on_item_destroyed))
            .ok_or(RegistrationError::InvalidDefinition)?;
        ITEM_DESTROYED
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: checked table and borrowed registration; the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_item_destroyed).read())(reg.reg, item_destroyed)
        })
    }

    /// Veto a proposed native item loss; read-only callback over a stack snapshot.
    pub fn on_item_loss(
        self,
        reg: &mut Registry<'_>,
        callback: ItemLoss,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, on_item_loss))
            .ok_or(RegistrationError::InvalidDefinition)?;
        ITEM_LOSS
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: checked table and borrowed registration; the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_item_loss).read())(reg.reg, item_loss)
        })
    }

    /// Ignore explosions (damage and knockback) for selected dropped stacks.
    pub fn on_item_explosion_immunity(
        self,
        reg: &mut Registry<'_>,
        callback: ItemExplosionImmunity,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::EntitiesV1,
                on_item_explosion_immunity
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        ITEM_EXPLOSION_IMMUNITY
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: checked table and borrowed registration; the trampoline is static.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_item_explosion_immunity).read())(
                reg.reg,
                item_explosion_immunity,
            )
        })
    }

    /// Set the unscaled native dimensions and optional pass-through block for a staged mob.
    pub fn mob_geometry(
        self,
        registry: &mut Registry<'_>,
        kind: &str,
        dimensions: [f32; 3],
        immovable: bool,
        pass_through: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, mob_geometry))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let [width, height, eyes] = dimensions;
        // SAFETY: the field is size checked and strings and registration are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).mob_geometry).read())(
                registry.reg,
                abi::Str::new(kind.as_bytes()),
                width,
                height,
                eyes,
                immovable,
                abi::Str::new(pass_through.as_bytes()),
            )
        })
    }
    /// Read recent events in the listener's range. Save the returned cursor for the next poll.
    pub fn game_events(
        self,
        world: World<'_>,
        mob: Entity<'_>,
        radius: f64,
        after: u64,
    ) -> Option<(u64, Vec<GameEventObservation>)> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, game_events))?;
        let mut events = Vec::new();
        // SAFETY: field is size checked; the callback copies into the live local vector.
        let cursor = unsafe {
            ((&raw const (*api).game_events).read())(
                world.raw(),
                mob.raw(),
                radius,
                after,
                (&raw mut events).cast(),
                collect_event,
            )
        };
        Some((cursor, events))
    }

    pub fn require_extension(
        self,
        extension: EntitiesExtension,
    ) -> Result<(), InterfaceUnavailable> {
        let (end, name) = match extension {
            EntitiesExtension::Movement => (
                std::mem::offset_of!(abi::EntitiesV1, has_indirect_passenger),
                "moddedmc:entities.movement",
            ),
            EntitiesExtension::Data => (
                std::mem::offset_of!(abi::EntitiesV1, set_data),
                "moddedmc:entities.data",
            ),
            EntitiesExtension::MayBuild => (
                std::mem::offset_of!(abi::EntitiesV1, may_build),
                "moddedmc:entities.may_build",
            ),
            EntitiesExtension::Player => (
                std::mem::offset_of!(abi::EntitiesV1, with_player_context),
                "moddedmc:entities.player",
            ),
            EntitiesExtension::Damage => (
                std::mem::offset_of!(abi::EntitiesV1, hurt),
                "moddedmc:entities.damage",
            ),
            EntitiesExtension::ScoreboardTags => (
                std::mem::offset_of!(abi::EntitiesV1, has_scoreboard_tag),
                "moddedmc:entities.scoreboard_tags",
            ),
            EntitiesExtension::Players => (
                std::mem::offset_of!(abi::EntitiesV1, players),
                "moddedmc:entities.players",
            ),
            EntitiesExtension::Carriers => (
                std::mem::offset_of!(abi::EntitiesV1, entities_matching),
                "moddedmc:entities.carriers",
            ),
            EntitiesExtension::CombatEffects => (
                std::mem::offset_of!(abi::EntitiesV1, attribute_value),
                "moddedmc:entities.combat_effects",
            ),
            EntitiesExtension::Freezing => (
                std::mem::offset_of!(abi::EntitiesV1, set_ticks_frozen),
                "moddedmc:entities.freezing",
            ),
            EntitiesExtension::Projectiles => (
                std::mem::offset_of!(abi::EntitiesV1, projectile_owner),
                "moddedmc:entities.projectiles",
            ),
            EntitiesExtension::CanFreeze => (
                std::mem::offset_of!(abi::EntitiesV1, can_freeze),
                "moddedmc:entities.can_freeze",
            ),
            EntitiesExtension::ShulkerBulletTarget => (
                std::mem::offset_of!(abi::EntitiesV1, shulker_bullet_target),
                "moddedmc:entities.shulker_bullet_target",
            ),
            EntitiesExtension::PlayerInventory => (
                std::mem::offset_of!(abi::EntitiesV1, player_inventory_stack),
                "moddedmc:entities.player_inventory",
            ),
            EntitiesExtension::PlayerFlight => (
                std::mem::offset_of!(abi::EntitiesV1, player_reset_attack),
                "moddedmc:entities.player_flight",
            ),
            EntitiesExtension::Attackable => (
                std::mem::offset_of!(abi::EntitiesV1, is_attackable),
                "moddedmc:entities.is_attackable",
            ),
            EntitiesExtension::EntityEvents => (
                std::mem::offset_of!(abi::EntitiesV1, set_custom_name),
                "moddedmc:entities.entity_events",
            ),
            EntitiesExtension::Senses => (
                std::mem::offset_of!(abi::EntitiesV1, game_events),
                "moddedmc:entities.senses",
            ),
            EntitiesExtension::ItemDestroyed => (
                std::mem::offset_of!(abi::EntitiesV1, on_item_destroyed),
                "moddedmc:entities.on_item_destroyed",
            ),
            EntitiesExtension::MobGeometry => (
                std::mem::offset_of!(abi::EntitiesV1, eye_height),
                "moddedmc:entities.mob_geometry",
            ),
            EntitiesExtension::GlobalLookup => (
                std::mem::offset_of!(abi::EntitiesV1, with_entity_uuid),
                "moddedmc:entities.with_entity_uuid",
            ),
            EntitiesExtension::IncomingDamage => (
                std::mem::offset_of!(abi::EntitiesV1, set_incoming_damage),
                "moddedmc:entities.set_incoming_damage",
            ),
            EntitiesExtension::CollisionBox => (
                std::mem::offset_of!(abi::EntitiesV1, collision_box_clear),
                "moddedmc:entities.collision_box_clear",
            ),
            EntitiesExtension::NativeMotion => (
                std::mem::offset_of!(abi::EntitiesV1, navigation_state),
                "moddedmc:entities.navigation_state",
            ),
            EntitiesExtension::ProjectileIdentity => (
                std::mem::offset_of!(abi::EntitiesV1, is_projectile),
                "moddedmc:entities.is_projectile",
            ),
            EntitiesExtension::DamageAccepted => (
                std::mem::offset_of!(abi::EntitiesV1, on_damage_accepted),
                "moddedmc:entities.on_damage_accepted",
            ),
            EntitiesExtension::DamageLoot => (
                std::mem::offset_of!(abi::EntitiesV1, drop_damage_loot),
                "moddedmc:entities.drop_damage_loot",
            ),
            EntitiesExtension::PreviousPosition => (
                std::mem::offset_of!(abi::EntitiesV1, previous_position),
                "moddedmc:entities.previous_position",
            ),
            EntitiesExtension::DamageObserved => (
                std::mem::offset_of!(abi::EntitiesV1, on_damage_observed),
                "moddedmc:entities.on_damage_observed",
            ),
            EntitiesExtension::DamageRejected => (
                std::mem::offset_of!(abi::EntitiesV1, on_damage_rejected),
                "moddedmc:entities.on_damage_rejected",
            ),
            EntitiesExtension::PerceptionState => (
                std::mem::offset_of!(abi::EntitiesV1, perception_state),
                "moddedmc:entities.perception_state",
            ),
            EntitiesExtension::WaterContact => (
                std::mem::offset_of!(abi::EntitiesV1, water_contact),
                "moddedmc:entities.water_contact",
            ),
            EntitiesExtension::FluidDepths => (
                std::mem::offset_of!(abi::EntitiesV1, fluid_depths),
                "moddedmc:entities.fluid_depths",
            ),
            EntitiesExtension::ItemLoss => (
                std::mem::offset_of!(abi::EntitiesV1, on_item_loss),
                "moddedmc:entities.on_item_loss",
            ),
            EntitiesExtension::CombatRandom => (
                std::mem::offset_of!(abi::EntitiesV1, combat_random_gaussian),
                "moddedmc:entities.combat_random",
            ),
            EntitiesExtension::DominantArm => (
                std::mem::offset_of!(abi::EntitiesV1, dominant_arm),
                "moddedmc:entities.dominant_arm",
            ),
            EntitiesExtension::PlayerActivity => (
                std::mem::offset_of!(abi::EntitiesV1, player_activity),
                "moddedmc:entities.player_activity",
            ),
            EntitiesExtension::ItemExplosionImmunity => (
                std::mem::offset_of!(abi::EntitiesV1, on_item_explosion_immunity),
                "moddedmc:entities.on_item_explosion_immunity",
            ),
            EntitiesExtension::MountedTeleport => (
                std::mem::offset_of!(abi::EntitiesV1, teleport_with_passengers),
                "moddedmc:entities.teleport_with_passengers",
            ),
            EntitiesExtension::JournaledData => (
                std::mem::offset_of!(abi::EntitiesV1, compare_data_archive),
                "moddedmc:entities.compare_data_archive",
            ),
            EntitiesExtension::JournaledDiscard => (
                std::mem::offset_of!(abi::EntitiesV1, discard_journaled),
                "moddedmc:entities.discard_journaled",
            ),
            EntitiesExtension::Arthropod => (
                std::mem::offset_of!(abi::EntitiesV1, is_arthropod),
                "moddedmc:entities.is_arthropod",
            ),
            EntitiesExtension::DisplayName => (
                std::mem::offset_of!(abi::EntitiesV1, display_name),
                "moddedmc:entities.display_name",
            ),
            EntitiesExtension::OnGroundSpawnPosition => (
                std::mem::offset_of!(abi::EntitiesV1, on_ground_spawn_position),
                "moddedmc:entities.on_ground_spawn_position",
            ),
            EntitiesExtension::GroundedArrowCleanup => (
                std::mem::offset_of!(abi::EntitiesV1, clean_grounded_arrows),
                "moddedmc:entities.clean_grounded_arrows",
            ),
            EntitiesExtension::HurtCooldown => (
                std::mem::offset_of!(abi::EntitiesV1, on_hurt_cooldown),
                "moddedmc:entities.on_hurt_cooldown",
            ),
            EntitiesExtension::VillagerPoiRelease => (
                std::mem::offset_of!(abi::EntitiesV1, discard_villager),
                "moddedmc:entities.villager_poi_release",
            ),
            EntitiesExtension::BurningRaidBanner => (
                std::mem::offset_of!(abi::EntitiesV1, burning_raid_banner),
                "moddedmc:entities.burning_raid_banner",
            ),
            EntitiesExtension::Pickable => (
                std::mem::offset_of!(abi::EntitiesV1, is_pickable),
                "moddedmc:entities.is_pickable",
            ),
            EntitiesExtension::VerticalCollision => (
                std::mem::offset_of!(abi::EntitiesV1, entity_vertical_collision),
                "moddedmc:entities.entity_vertical_collision",
            ),
            EntitiesExtension::MotionTrace => (
                std::mem::offset_of!(abi::EntitiesV1, trace_motion),
                "moddedmc:entities.trace_motion",
            ),
            EntitiesExtension::RidingQueries => (
                std::mem::offset_of!(abi::EntitiesV1, controlling_passenger),
                "moddedmc:entities.riding_queries",
            ),
            EntitiesExtension::AnimalClass => (
                std::mem::offset_of!(abi::EntitiesV1, is_animal),
                "moddedmc:entities.is_animal",
            ),
            EntitiesExtension::EnemyClass => (
                std::mem::offset_of!(abi::EntitiesV1, is_enemy),
                "moddedmc:entities.is_enemy",
            ),
            EntitiesExtension::CrouchingPose => (
                std::mem::offset_of!(abi::EntitiesV1, is_crouching),
                "moddedmc:entities.is_crouching",
            ),
            EntitiesExtension::WorldRandom => (
                std::mem::offset_of!(abi::EntitiesV1, world_random_int),
                "moddedmc:entities.world_random_int",
            ),
            EntitiesExtension::EquineControl => (
                std::mem::offset_of!(abi::EntitiesV1, equine_control),
                "moddedmc:entities.equine_control",
            ),
            EntitiesExtension::ArrowHitFeedback => (
                std::mem::offset_of!(abi::EntitiesV1, notify_arrow_hit),
                "moddedmc:entities.notify_arrow_hit",
            ),
            EntitiesExtension::SimulatedPlayer => (
                std::mem::offset_of!(abi::EntitiesV1, is_simulated_player),
                "moddedmc:entities.is_simulated_player",
            ),
            EntitiesExtension::VehicleLaunch => (
                std::mem::offset_of!(abi::EntitiesV1, launch_from_vehicle),
                "moddedmc:entities.launch_from_vehicle",
            ),
            EntitiesExtension::MobCollisionControl => (
                std::mem::offset_of!(abi::EntitiesV1, set_mob_collision_disabled),
                "moddedmc:entities.set_mob_collision_disabled",
            ),
            EntitiesExtension::PlayerFloatingTicks => (
                std::mem::offset_of!(abi::EntitiesV1, reset_player_floating_ticks),
                "moddedmc:entities.reset_player_floating_ticks",
            ),
        };
        if self.0.size >= end + size_of::<usize>() {
            Ok(())
        } else {
            Err(InterfaceUnavailable { name, version: 1 })
        }
    }

    /// Remove loaded native arrows/tridents with disallowed pickup and ground time
    /// strictly above the threshold. None on older hosts.
    pub fn clean_grounded_arrows(self, world: World<'_>, threshold: u32) -> Option<usize> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, clean_grounded_arrows))?;
        // SAFETY: the world is borrowed and the appended slot is size checked.
        Some(unsafe { ((&raw const (*api).clean_grounded_arrows).read())(world.raw(), threshold) })
    }

    /// Check the proposed adult spawn box against loaded blocks, entities and the border.
    pub fn mob_spawn_clear(self, world: World<'_>, kind: &str, position: [f64; 3]) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, mob_spawn_clear))
        else {
            return false;
        };
        // SAFETY: field is size checked, world and kind are borrowed during the call.
        unsafe {
            ((&raw const (*api).mob_spawn_clear).read())(
                world.raw(),
                abi::Str::new(kind.as_bytes()),
                abi::Vec3(position),
            )
        }
    }

    /// Vanilla ON_GROUND placement for the specified vanilla entity type.
    /// Checks the floor, feet, head, fluids and border without loading chunks.
    /// Does not test entity clearance, light, difficulty or other spawn rules.
    /// False for unknown types, unavailable positions or older hosts.
    pub fn on_ground_spawn_position(self, world: World<'_>, kind: &str, pos: Pos) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            on_ground_spawn_position
        )) else {
            return false;
        };
        // SAFETY: field is size checked, world and kind are borrowed during the call.
        unsafe {
            ((&raw const (*api).on_ground_spawn_position).read())(
                world.raw(),
                abi::Str::from(kind),
                pos,
            )
        }
    }

    /// Visit a loaded entity by UUID in any server dimension. Neither handle escapes the callback.
    pub fn with_entity_uuid<F: FnOnce(World<'_>, Entity<'_>) -> T, T>(
        self,
        world: World<'_>,
        uuid: [u8; 16],
        f: F,
    ) -> Option<T> {
        struct Visit<F, T> {
            f: Option<F>,
            out: Option<T>,
        }
        unsafe extern "C" fn visit<F: FnOnce(World<'_>, Entity<'_>) -> T, T>(
            ctx: *mut c_void,
            world: abi::WorldRef,
            raw: abi::EntityRef,
        ) {
            // SAFETY: ctx is the matching Visit for this synchronous call.
            let ctx = unsafe { &mut *ctx.cast::<Visit<F, T>>() };
            guard("entity uuid visit", (), || {
                if let (Some(f), Some(world), Some(entity)) =
                    (ctx.f.take(), World::borrowed(world), Entity::borrowed(raw))
                {
                    ctx.out = Some(f(world, entity));
                }
            });
        }
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, with_entity_uuid))?;
        let mut ctx = Visit {
            f: Some(f),
            out: None,
        };
        // SAFETY: uuid and ctx are valid throughout the synchronous host call.
        unsafe {
            ((&raw const (*api).with_entity_uuid).read())(
                world.raw(),
                &uuid,
                (&raw mut ctx).cast(),
                visit::<F, T>,
            );
        }
        ctx.out
    }

    /// Run `f` with the loaded entity `id`; `None` when it isn't there or this host lacks lookup. Needs
    /// `EntitiesExtension::Movement`. Visitor panics resume after the host call returns.
    pub fn with_entity<F: FnOnce(Entity<'_>) -> T, T>(
        self,
        world: World<'_>,
        id: i32,
        f: F,
    ) -> Option<T> {
        self.with_raw_entity(world.raw(), id, f)
    }

    fn with_raw_entity<F: FnOnce(Entity<'_>) -> T, T>(
        self,
        world: abi::WorldRef,
        id: i32,
        f: F,
    ) -> Option<T> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, with_entity))?;
        struct Visit<'f, F, T> {
            f: Option<F>,
            api: InterfacePrefix<abi::EntitiesV1>,
            out: &'f mut Option<std::thread::Result<T>>,
        }
        unsafe extern "C" fn visit<F: FnOnce(Entity<'_>) -> T, T>(
            ctx: *mut c_void,
            raw: abi::EntityRef,
        ) {
            // SAFETY: ctx is the Visit below, live and exclusive for this call.
            let visit = unsafe { &mut *ctx.cast::<Visit<'_, F, T>>() };
            if let Some(f) = visit.f.take() {
                *visit.out = Some(catch_unwind(AssertUnwindSafe(|| {
                    f(Entity {
                        raw,
                        api: visit.api,
                        scope: PhantomData,
                    })
                })));
            }
        }
        let mut out = None;
        let mut ctx = Visit {
            f: Some(f),
            api: self.0,
            out: &mut out,
        };
        // SAFETY: the field is size checked; ctx outlives the call and matches visit's type.
        unsafe {
            ((&raw const (*api).with_entity).read())(
                world,
                id,
                (&raw mut ctx).cast(),
                visit::<F, T>,
            );
        }
        match out {
            Some(Ok(value)) => Some(value),
            Some(Err(panic)) => resume_unwind(panic),
            None => None,
        }
    }

    /// Ids of the entities whose boxes intersect `min..max`, except `except`. Needs
    /// `EntitiesExtension::Movement`.
    pub fn entities_in(
        self,
        world: World<'_>,
        min: [f64; 3],
        max: [f64; 3],
        except: i32,
    ) -> Vec<i32> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, entities_in))
        else {
            return Vec::new();
        };
        let mut ids = vec![0; MAX_QUERY];
        // SAFETY: the field is size checked and `ids` has the capacity passed.
        let count = unsafe {
            ((&raw const (*api).entities_in).read())(
                world.raw(),
                abi::Vec3(min),
                abi::Vec3(max),
                except,
                ids.as_mut_ptr(),
                ids.len(),
            )
        };
        ids.truncate(count.min(MAX_QUERY));
        ids
    }

    /// Ids of the world's players, spectators and dead ones included. Needs
    /// `EntitiesExtension::Players`.
    pub fn players(self, world: World<'_>) -> Vec<i32> {
        let Some(api) = self.0.upto(std::mem::offset_of!(abi::EntitiesV1, players)) else {
            return Vec::new();
        };
        let mut ids = vec![0; 64];
        loop {
            // SAFETY: the field is size checked and `ids` has the capacity passed.
            let count = unsafe {
                ((&raw const (*api).players).read())(world.raw(), ids.as_mut_ptr(), ids.len())
            };
            if count <= ids.len() {
                ids.truncate(count);
                return ids;
            }
            ids.resize(count, 0);
        }
    }

    /// Every entity whose box intersects `min..max`, except `except` and those with any
    /// `exclude` flag bit, however many there are. Needs `EntitiesExtension::Carriers`.
    pub fn entities_matching(
        self,
        world: World<'_>,
        min: [f64; 3],
        max: [f64; 3],
        except: i32,
        exclude: u32,
    ) -> Vec<i32> {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, entities_matching))
        else {
            return Vec::new();
        };
        let mut ids = vec![0; MAX_QUERY];
        let mut written = 0;
        loop {
            let tail = &mut ids[written..];
            let capacity = tail.len();
            // SAFETY: the field is size checked and `tail` has the capacity passed.
            let remaining = unsafe {
                ((&raw const (*api).entities_matching).read())(
                    world.raw(),
                    abi::Vec3(min),
                    abi::Vec3(max),
                    except,
                    exclude,
                    written,
                    tail.as_mut_ptr(),
                    capacity,
                )
            };
            if remaining <= capacity {
                ids.truncate(written + remaining);
                return ids;
            }
            ids.resize(written + remaining, 0);
            written += capacity;
        }
    }

    /// Spawn a saved `abi::CARRIER_*` entity with mod data `nbt` under `key`. `None` when it
    /// couldn't be spawned. Needs `EntitiesExtension::Carriers`.
    pub fn spawn_carrier(
        self,
        world: World<'_>,
        kind: u8,
        position: [f64; 3],
        key: &str,
        nbt: &[u8],
    ) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, spawn_carrier))?;
        // SAFETY: the field is size checked and the slices are borrowed for the call.
        let id = unsafe {
            ((&raw const (*api).spawn_carrier).read())(
                world.raw(),
                kind,
                abi::Vec3(position),
                abi::Str::new(key.as_bytes()),
                abi::Str::new(nbt),
            )
        };
        (id >= 0).then_some(id)
    }

    /// Vanilla `Block.entityInside` for every content block this mod registers.
    pub fn on_entity_inside(
        self,
        reg: &mut Registry<'_>,
        callback: Inside,
    ) -> Result<(), RegistrationError> {
        if INSIDE.set(callback).is_err() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: registration is live and the trampoline is a static function.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).on_entity_inside).read())(reg.reg, inside)
        })
    }
}

impl Entity<'_> {
    /// Native navigation malus at a block. Negative values are blocked.
    /// Returns None for actors without navigation or hosts without this extension.
    pub fn path_malus(self, pos: Pos) -> Option<f32> {
        let host = crate::HOST.load(std::sync::atomic::Ordering::Acquire);
        if host.is_null() {
            return None;
        }
        // SAFETY: the size field is part of every supported host prefix.
        if unsafe { (&raw const (*host).size).read() }
            < std::mem::offset_of!(abi::HostApi, actor_path_malus) + std::mem::size_of::<usize>()
        {
            return None;
        }
        // SAFETY: the checked prefix contains the function and the actor is borrowed.
        let malus = unsafe {
            ((&raw const (*host).actor_path_malus).read())(self.raw, pos.x, pos.y, pos.z)
        };
        malus.is_finite().then_some(malus)
    }

    /// Read the player's native burning, sprinting and block destruction state.
    /// Returns None for non-players or hosts without the extension.
    pub fn player_activity(self) -> Option<abi::PlayerActivity> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_activity))?;
        let mut state = abi::PlayerActivity::default();
        // SAFETY: the appended field is size checked and the output is writable.
        unsafe { ((&raw const (*api).player_activity).read())(self.raw, &mut state) }
            .then_some(state)
    }

    /// Read the native player's ordinary falling state.
    pub fn player_fall_state(self) -> Option<abi::PlayerFallState> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_fall_state))?;
        let mut state = abi::PlayerFallState::default();
        // SAFETY: size checked, output and entity live for the call.
        unsafe { ((&raw const (*api).player_fall_state).read())(self.raw, &raw mut state) }
            .then_some(state)
    }

    /// An entity another interface's callback passed in, when this mod required the table.
    pub(crate) fn borrowed(raw: abi::EntityRef) -> Option<Self> {
        (!raw.is_null()).then_some(())?;
        Some(Entity {
            raw,
            api: *TABLE.get()?,
            scope: PhantomData,
        })
    }

    pub fn view(self) -> Option<EntityView> {
        let mut view = EntityView::default();
        // SAFETY: the entity is live for this callback and the output is a local.
        unsafe { ((&raw const (*self.api.ptr).view).read())(self.raw, &raw mut view) }
            .then_some(view)
    }

    /// Whether native movement collided horizontally.
    pub fn horizontal_collision(self) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            entity_horizontal_collision
        ))?;
        // SAFETY: the checked prefix contains the function and the entity is borrowed.
        match unsafe { ((&raw const (*api).entity_horizontal_collision).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Whether native movement collided vertically.
    pub fn vertical_collision(self) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            entity_vertical_collision
        ))?;
        // SAFETY: the checked prefix contains the function and the entity is borrowed.
        match unsafe { ((&raw const (*api).entity_vertical_collision).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Whether the entity is inside a suffocating wall.
    pub fn in_wall(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, entity_in_wall))?;
        // SAFETY: the checked prefix contains the function and the entity is borrowed.
        match unsafe { ((&raw const (*api).entity_in_wall).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Trace current native motion without moving the entity or running impact effects.
    pub fn trace_motion<F: Fn(Entity<'_>) -> bool>(self, filter: F) -> Option<MotionHit> {
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: the host calls synchronously within the filter's lifetime.
            let filter = unsafe { &*context.cast::<F>() };
            guard("motion trace filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, trace_motion))?;
        let mut pos = Pos::default();
        let mut face = 0;
        let mut id = -1;
        // SAFETY: size checked field; the entity, filter and output pointers are borrowed for this call.
        match unsafe {
            ((&raw const (*api).trace_motion).read())(
                self.raw,
                (&raw const filter).cast(),
                accept::<F>,
                &raw mut pos,
                &raw mut face,
                &raw mut id,
            )
        } {
            0 => Some(MotionHit::Miss),
            1 => Some(MotionHit::Block { pos, face }),
            2 => Some(MotionHit::Entity(id)),
            _ => None,
        }
    }

    /// Native eye height relative to the entity's feet.
    pub fn eye_height(self) -> Option<f64> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, eye_height))?;
        // SAFETY: the checked prefix contains this function; the entity is borrowed.
        let height = unsafe { ((&raw const (*api).eye_height).read())(self.raw) };
        height.is_finite().then_some(height)
    }

    /// Native fluid contact: (body in water, underwater including eyes, body in lava).
    pub fn water_contact(self) -> Option<(bool, bool, bool)> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, water_contact))?;
        // SAFETY: the size-checked field borrows this entity for the call.
        let flags = unsafe { ((&raw const (*api).water_contact).read())(self.raw) };
        (flags >= 0).then_some((flags & 1 != 0, flags & 2 != 0, flags & 4 != 0))
    }

    /// Native water and lava heights above this entity's bounding-box floor.
    pub fn fluid_depths(self) -> Option<[f64; 2]> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, fluid_depths))?;
        let mut depths = [0.; 2];
        // SAFETY: the field is size checked and the entity and output are borrowed.
        unsafe { ((&raw const (*api).fluid_depths).read())(self.raw, &raw mut depths) }
            .then_some(depths)
    }

    /// Snapshot the support, outward direction and named-root saved stack of a
    /// native item frame. Empty frames return an empty stack.
    pub fn item_frame(self) -> Option<(crate::Pos, u8, Vec<u8>)> {
        let table = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, item_frame))?;
        let mut position = crate::Pos::default();
        let mut face = 0;
        let mut stack = Vec::new();
        // SAFETY: the table field, entity, and owned outputs are live for the call.
        unsafe {
            ((&raw const (*table).item_frame).read())(
                self.raw,
                &raw mut position,
                &raw mut face,
                crate::content::sink(&mut stack),
            )
        }
        .then_some((position, face, stack))
    }

    /// Checks a vanilla scoreboard tag. Returns false on hosts missing this extension.
    pub fn has_scoreboard_tag(self, tag: &str) -> bool {
        // SAFETY: the table size covers the field and the tag and entity are live for the call.
        self.api.size
            >= std::mem::offset_of!(abi::EntitiesV1, has_scoreboard_tag) + size_of::<usize>()
            && unsafe {
                ((&raw const (*self.api.ptr).has_scoreboard_tag).read())(self.raw, crate::s(tag))
            }
    }

    /// True for a native server-owned player without a connected game client.
    pub fn is_simulated_player(self) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_simulated_player))
        else {
            return false;
        };
        // SAFETY: the table includes this field and the entity belongs to this callback.
        unsafe { ((&raw const (*api).is_simulated_player).read())(self.raw) }
    }

    pub fn type_id(self) -> &'static str {
        // SAFETY: the host returns a static resource name.
        unsafe { ((&raw const (*self.api.ptr).type_id).read())(self.raw).str() }
    }

    /// The fully qualified carrier ID, for example "minecraft:villager".
    /// On older hosts this falls back to the resource name from type_id.
    pub fn registry_id(self) -> &'static str {
        let Some(table) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, registry_id))
        else {
            return self.type_id();
        };
        // SAFETY: the size-checked table returns static registry text.
        unsafe { ((&raw const (*table).registry_id).read())(self.raw).str() }
    }

    /// Plain display text in the server's English locale, copied during this call.
    /// Returns None on hosts without the extension or if the query fails.
    pub fn display_name(self) -> Option<String> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, display_name))?;
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the size-checked entry borrows the entity and sink only for this call.
        if unsafe { ((&raw const (*api).display_name).read())(self.raw, sink) } {
            String::from_utf8(bytes).ok()
        } else {
            None
        }
    }

    pub fn change(self, change: &EntityChange) -> bool {
        // SAFETY: the entity is live for this callback and the change is borrowed for the call.
        unsafe { ((&raw const (*self.api.ptr).change).read())(self.raw, change) }
    }

    // The rest need `EntitiesExtension::Movement`.

    pub fn id(self) -> i32 {
        let Some(api) = self.api.upto(std::mem::offset_of!(abi::EntitiesV1, id)) else {
            return 0;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).id).read())(self.raw) }
    }

    /// The number of ticks this entity has existed, including item entities.
    pub fn age(self) -> Option<i32> {
        let api = self.api.upto(std::mem::offset_of!(abi::EntitiesV1, age))?;
        // SAFETY: the checked prefix includes the function and the entity is borrowed.
        let age = unsafe { ((&raw const (*api).age).read())(self.raw) };
        (age >= 0).then_some(age)
    }

    /// `ENTITY_ALIVE`, `ENTITY_SNEAKING`, `ENTITY_FLYING`, `ENTITY_HANGING` and
    /// `ENTITY_PUSH_IGNORED` bits, plus additional flags on newer hosts.
    pub fn flags(self) -> u32 {
        let Some(api) = self.api.upto(std::mem::offset_of!(abi::EntitiesV1, flags)) else {
            return 0;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).flags).read())(self.raw) }
    }

    /// Vanilla `Entity.move(MoverType.SELF, delta)`.
    pub fn move_by(self, delta: [f64; 3]) {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, move_by))
        else {
            return;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).move_by).read())(self.raw, abi::Vec3(delta)) }
    }

    pub fn set_position(self, position: [f64; 3]) {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_position))
        else {
            return;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).set_position).read())(self.raw, abi::Vec3(position)) }
    }

    /// Snap a vehicle and its passengers to a checked destination in their current world.
    /// The optional portal trail uses `portal_particles` evenly spaced samples.
    /// `after_vehicle` receives the vehicle's silent flag before passenger corrections.
    pub fn teleport_with_passengers<F: FnOnce(bool)>(
        self,
        position: [f64; 3],
        portal_particles: u8,
        after_vehicle: F,
    ) -> bool {
        let Some(api) = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            teleport_with_passengers
        )) else {
            return false;
        };
        unsafe extern "C" fn visit<F: FnOnce(bool)>(ctx: *mut c_void, silent: bool) {
            // SAFETY: ctx points to the live callback slot below.
            if let Some(f) = unsafe { &mut *ctx.cast::<Option<F>>() }.take() {
                guard("mounted teleport effects", (), || f(silent));
            }
        }
        let mut callback = Some(after_vehicle);
        // SAFETY: the field is size checked and the callback is borrowed synchronously.
        unsafe {
            ((&raw const (*api).teleport_with_passengers).read())(
                self.raw,
                abi::Vec3(position),
                portal_particles,
                (&raw mut callback).cast(),
                visit::<F>,
            )
        }
    }

    pub fn body(self) -> Option<EntityBody> {
        let api = self.api.upto(std::mem::offset_of!(abi::EntitiesV1, body))?;
        let mut body = EntityBody::default();
        // SAFETY: the entity is live for this callback and the output is a local.
        unsafe { ((&raw const (*api).body).read())(self.raw, &raw mut body) }.then_some(body)
    }

    pub fn reset_fall_distance(self) {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, reset_fall_distance))
        else {
            return;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).reset_fall_distance).read())(self.raw) }
    }

    /// Reset the connection's floating counters for validated server-controlled movement.
    /// Does not grant flight. False for nonplayers or hosts without the extension.
    pub fn reset_player_floating_ticks(self) -> bool {
        let Some(api) = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            reset_player_floating_ticks
        )) else {
            return false;
        };
        // SAFETY: the entity is live for this callback and the appended slot is present.
        unsafe { ((&raw const (*api).reset_player_floating_ticks).read())(self.raw) }
    }

    /// Vanilla `LivingEntity.addEffect`.
    pub fn add_effect(
        self,
        effect: &str,
        duration: i32,
        amplifier: u8,
        ambient: bool,
        visible: bool,
    ) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, add_effect))
        else {
            return false;
        };
        // SAFETY: the entity is live and the id is borrowed for the call.
        unsafe {
            ((&raw const (*api).add_effect).read())(
                self.raw,
                abi::Str::new(effect.as_bytes()),
                duration,
                amplifier,
                ambient,
                visible,
            )
        }
    }

    /// The `minecraft:step_height` base value, `None` when the entity isn't living.
    pub fn step_height(self) -> Option<f64> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, step_height))?;
        // SAFETY: the entity is live for this callback.
        let value = unsafe { ((&raw const (*api).step_height).read())(self.raw) };
        (!value.is_nan()).then_some(value)
    }

    /// Vanilla `Entity.hasIndirectPassenger`.
    pub fn has_indirect_passenger(self, other: i32) -> bool {
        let Some(api) = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            has_indirect_passenger
        )) else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).has_indirect_passenger).read())(self.raw, other) }
    }

    /// Refresh adult carrier dimensions for this logical mod mob. Native
    /// age and scale modifiers still apply. Reapply on load if needed.
    pub fn set_mob_dimensions(self, [width, height, eye_height]: [f32; 3]) -> bool {
        let Some(table) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_mob_dimensions))
        else {
            return false;
        };
        // SAFETY: the table field and entity are borrowed through the call.
        unsafe {
            ((&raw const (*table).set_mob_dimensions).read())(self.raw, width, height, eye_height)
        }
    }

    /// Read a mod-owned byte array saved on this entity.
    pub fn opaque_data(self, key: &str) -> Option<Vec<u8>> {
        let table = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, opaque_data))?;
        let mut bytes = Vec::new();
        // SAFETY: the field, entity, key and sink are valid through this call.
        unsafe {
            ((&raw const (*table).opaque_data).read())(
                self.raw,
                crate::s(key),
                crate::content::sink(&mut bytes),
            )
        }
        .then_some(bytes)
    }

    /// Save opaque bytes on a live entity. Empty removes the key.
    pub fn set_opaque_data(self, key: &str, bytes: &[u8]) -> bool {
        let Some(table) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_opaque_data))
        else {
            return false;
        };
        // SAFETY: the field, entity and byte slices are valid through this call.
        unsafe {
            ((&raw const (*table).set_opaque_data).read())(
                self.raw,
                crate::s(key),
                abi::Str::new(bytes),
            )
        }
    }

    /// The compound saved on this entity under `key`, as Java named-root NBT. Needs
    /// `EntitiesExtension::Data`.
    pub fn data(self, key: &str) -> Option<Vec<u8>> {
        let api = self.api.upto(std::mem::offset_of!(abi::EntitiesV1, data))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the entity is live for the callback and the sink collects synchronously.
        unsafe { ((&raw const (*api).data).read())(self.raw, abi::Str::new(key.as_bytes()), sink) }
            .then_some(data)
    }

    /// Save a compound under `key`, as Java named-root NBT; empty removes it. Needs
    /// `EntitiesExtension::Data`.
    pub fn set_data(self, key: &str, nbt: &[u8]) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_data))
        else {
            return false;
        };
        // SAFETY: the entity is live for the callback and both slices are borrowed for the call.
        unsafe {
            ((&raw const (*api).set_data).read())(
                self.raw,
                abi::Str::new(key.as_bytes()),
                abi::Str::new(nbt),
            )
        }
    }

    /// Atomically replace custom entity NBT and a registered, durably saved archive.
    /// Empty entity NBT denotes absence; empty archive bytes are a present value.
    /// Both owners must change. The caller owns item conservation in both images.
    /// Needs `EntitiesExtension::JournaledData`.
    pub fn compare_data_archive(
        self,
        key: &str,
        expected: &[u8],
        replacement: &[u8],
        archive: crate::saved_data::Key,
        archive_expected: &[u8],
        archive_replacement: &[u8],
    ) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, compare_data_archive))
        else {
            return false;
        };
        // SAFETY: the entity and all input slices are borrowed for this synchronous call.
        unsafe {
            ((&raw const (*api).compare_data_archive).read())(
                self.raw,
                abi::Str::new(key.as_bytes()),
                abi::Str::new(expected),
                abi::Str::new(replacement),
                archive.0,
                abi::Str::new(archive_expected),
                abi::Str::new(archive_replacement),
            )
        }
    }

    /// Native Animal class of the carrier. None on older hosts.
    pub fn is_animal(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_animal))?;
        // SAFETY: the appended field is size checked and the entity is borrowed.
        match unsafe { ((&raw const (*api).is_animal).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Native Enemy classification of the carrier. None on older hosts.
    pub fn is_enemy(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_enemy))?;
        // SAFETY: the appended field is size checked and the entity is borrowed.
        match unsafe { ((&raw const (*api).is_enemy).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// True when the loaded entity implements the native abstract horse class.
    pub fn is_equine(self) -> bool {
        self.api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_equine))
            .is_some_and(|api| {
                // SAFETY: the field was size checked and the entity is borrowed for the call.
                unsafe { ((&raw const (*api).is_equine).read())(self.raw) }
            })
    }

    /// Toggle native equine AI and optionally set the driven gait.
    pub fn equine_control(self, disable_ai: bool, speed: Option<f32>) -> bool {
        self.api
            .upto(std::mem::offset_of!(abi::EntitiesV1, equine_control))
            .is_some_and(|api| {
                // SAFETY: the field was size checked and the entity is borrowed for the call.
                unsafe {
                    ((&raw const (*api).equine_control).read())(
                        self.raw,
                        disable_ai,
                        speed.unwrap_or(-1.0),
                    )
                }
            })
    }

    /// Send the native arrow hit notification if both participants are different players.
    pub fn notify_arrow_hit(self, target: Self) -> bool {
        self.api
            .upto(std::mem::offset_of!(abi::EntitiesV1, notify_arrow_hit))
            .is_some_and(|api| {
                // SAFETY: the field is size checked and both entities are borrowed.
                unsafe { ((&raw const (*api).notify_arrow_hit).read())(self.raw, target.raw) }
            })
    }

    /// Actual crouching pose, independent of sneak input. None on older hosts.
    pub fn is_crouching(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_crouching))?;
        // SAFETY: the appended field is size checked and the entity is borrowed.
        match unsafe { ((&raw const (*api).is_crouching).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Native entity type membership in minecraft:arthropod.
    pub fn is_arthropod(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_arthropod))?;
        // SAFETY: the appended field is size checked and the entity is borrowed.
        match unsafe { ((&raw const (*api).is_arthropod).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Vanilla `Player.mayBuild()`: false for other entities and for Adventure and Spectator
    /// players. `EntitiesExtension::MayBuild`.
    pub fn may_build(self) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, may_build))
        else {
            return false;
        };
        // SAFETY: the entity is live for the callback.
        unsafe { ((&raw const (*api).may_build).read())(self.raw) }
    }

    pub fn set_step_height(self, value: f64) {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_step_height))
        else {
            return;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).set_step_height).read())(self.raw, value) }
    }

    // The rest need `EntitiesExtension::Carriers`.

    /// Vanilla `Entity.discard()`. Returns true only if this call claimed the removal.
    pub fn discard(self) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, discard))
        else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).discard).read())(self.raw) }
    }

    /// Discard a vanilla villager and release its home and meeting POIs.
    /// The job site is released only when requested; failed removal leaves POIs alone.
    pub fn discard_villager(self, release_job_site: bool) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, discard_villager))
        else {
            return false;
        };
        // SAFETY: the entity is borrowed and the appended slot is size checked.
        unsafe { ((&raw const (*api).discard_villager).read())(self.raw, release_job_site) }
    }

    /// Whether this is a burning dropped native raid captain banner.
    pub fn burning_raid_banner(self) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, burning_raid_banner))
        else {
            return false;
        };
        // SAFETY: the entity is borrowed and the appended slot is size checked.
        unsafe { ((&raw const (*api).burning_raid_banner).read())(self.raw) }
    }

    /// Durably discard this saved root entity and replace the caller's archive.
    /// Run during the serial world tick. The pure planner receives the complete
    /// saved entity NBT and must account for its contents in the replacement.
    /// Return None to reject; do not mutate the world or any inventory in the
    /// planner. On success the archive already contains the replacement.
    pub fn discard_journaled<F: FnOnce(&[u8]) -> Option<Vec<u8>>>(
        self,
        world: crate::content::World<'_>,
        key: crate::saved_data::Key,
        expected: Option<&[u8]>,
        plan: F,
    ) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, discard_journaled))
        else {
            return false;
        };
        unsafe extern "C" fn visit<F: FnOnce(&[u8]) -> Option<Vec<u8>>>(
            ctx: *mut c_void,
            record: abi::Str,
            out: abi::Sink,
        ) -> bool {
            // SAFETY: ctx points to the live callback slot; the record is borrowed.
            let (callback, record) = unsafe { (&mut *ctx.cast::<Option<F>>(), record.bytes()) };
            let Some(plan) = callback.take() else {
                return false;
            };
            let Some(replacement) = guard("journaled discard plan", None, || plan(record)) else {
                return false;
            };
            // SAFETY: the host copies the replacement before the sink returns.
            unsafe { (out.put)(out.ctx, 0, abi::Str::new(&replacement)) };
            true
        }
        let mut callback = Some(plan);
        // SAFETY: the table field is size checked and all arguments live for the call.
        unsafe {
            ((&raw const (*api).discard_journaled).read())(
                world.raw(),
                self.raw,
                key.0,
                expected.is_some(),
                abi::Str::new(expected.unwrap_or_default()),
                (&raw mut callback).cast(),
                visit::<F>,
            )
        }
    }

    /// Vanilla `Entity.startRiding(vehicle, force)`.
    pub fn start_riding(self, vehicle: i32, force: bool) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, start_riding))
        else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).start_riding).read())(self.raw, vehicle, force) }
    }

    /// Vanilla `Entity.stopRiding()`; false when it wasn't riding.
    pub fn stop_riding(self) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, stop_riding))
        else {
            return false;
        };
        // SAFETY: the entity is live for this callback.
        unsafe { ((&raw const (*api).stop_riding).read())(self.raw) }
    }

    /// A direct rider in the requested stable seat. None for a vacant seat or a
    /// vehicle without stable seating.
    pub fn seat_occupant(self, index: usize) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, seat_occupant))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        let id = unsafe { ((&raw const (*api).seat_occupant).read())(self.raw, index) };
        (id >= 0).then_some(id)
    }

    /// The native vehicle's controller. Use seat_occupant for a mod-owned helm.
    pub fn controlling_passenger(self) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, controlling_passenger))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        let id = unsafe { ((&raw const (*api).controlling_passenger).read())(self.raw) };
        (id >= 0).then_some(id)
    }

    /// Dismount without the ordinary landing offset and apply a launch velocity.
    /// Nonzero spin ticks enable the native player riptide pose with zero base damage.
    pub fn launch_from_vehicle(
        self,
        vehicle: Entity<'_>,
        position: [f64; 3],
        velocity: [f64; 3],
        spin_ticks: u8,
    ) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, launch_from_vehicle))
        else {
            return false;
        };
        // SAFETY: the extension is present and both entity references stay live for this call.
        unsafe {
            ((&raw const (*api).launch_from_vehicle).read())(
                self.raw,
                vehicle.raw,
                abi::Vec3(position),
                abi::Vec3(velocity),
                spin_ticks,
            )
        }
    }

    /// The id of the entity this one rides.
    pub fn vehicle(self) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, vehicle))?;
        // SAFETY: the entity is live for this callback.
        let id = unsafe { ((&raw const (*api).vehicle).read())(self.raw) };
        (id != 0).then_some(id)
    }
}

unsafe extern "C" fn collect_event(
    context: *mut c_void,
    kind: abi::Str,
    position: abi::Vec3,
    id: i32,
    uuid: *const [u8; 16],
    flags: u32,
    tick: i64,
) {
    guard("game event observation", (), || {
        // SAFETY: the synchronous caller passes our local vector and borrowed event data.
        let events = unsafe { &mut *context.cast::<Vec<GameEventObservation>>() };
        let source = unsafe { uuid.as_ref() }.map(|uuid| (id, *uuid));
        let kind = unsafe { kind.str() }.to_owned();
        events.push(GameEventObservation {
            kind,
            position: position.0,
            source,
            flags,
            tick,
        });
    });
}

impl crate::Player<'_> {
    /// The live numeric permission level (0 through 4), if supported by the host.
    pub fn permission_level(&self) -> Option<u8> {
        let api = TABLE.get()?.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            player_permission_level
        ))?;
        // SAFETY: checked field and callback-scoped player.
        let level = unsafe { ((&raw const (*api).player_permission_level).read())(self.raw) };
        u8::try_from(level).ok().filter(|level| *level <= 4)
    }

    /// Whether the player is currently listed as an operator, including level 0.
    pub fn is_listed_operator(&self) -> Option<bool> {
        let api = TABLE.get()?.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            player_is_listed_operator
        ))?;
        // SAFETY: checked field and callback-scoped player.
        match unsafe { ((&raw const (*api).player_is_listed_operator).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Resolve the player's current named permission, including explicit server grants.
    pub fn has_named_permission(&self, name: &str) -> Option<bool> {
        let api = TABLE.get()?.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            player_has_named_permission
        ))?;
        // SAFETY: checked field, callback-scoped player and borrowed name.
        match unsafe {
            ((&raw const (*api).player_has_named_permission).read())(self.raw, abi::Str::from(name))
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Borrow the current world and player entity while handling a player callback.
    /// Requires `EntitiesExtension::Player`, and `None` until both [`require`] and
    /// [`crate::content::require`] have succeeded.
    pub fn with_entity_context<F, T>(&self, visit: F) -> Option<T>
    where
        F: FnOnce(World<'_>, Entity<'_>) -> T,
    {
        unsafe extern "C" fn call<F, T>(
            context: *mut c_void,
            world: abi::WorldRef,
            entity: abi::EntityRef,
        ) where
            F: FnOnce(World<'_>, Entity<'_>) -> T,
        {
            // SAFETY: the pointer names the tuple below and the host borrows it exclusively.
            let (visit, output) = unsafe { &mut *context.cast::<(Option<F>, Option<T>)>() };
            if let (Some(visit), Some(world), Some(entity)) = (
                visit.take(),
                World::borrowed(world),
                Entity::borrowed(entity),
            ) {
                *output =
                    crate::guard("player entity context", None, || Some(visit(world, entity)));
            }
        }
        let api = *TABLE.get()?;
        Entities(api)
            .require_extension(EntitiesExtension::Player)
            .ok()?;
        let mut context = (Some(visit), None);
        // SAFETY: the extension was checked and the tuple is borrowed until the synchronous visit returns.
        unsafe {
            ((&raw const (*api.ptr).with_player_context).read())(
                self.raw,
                (&raw mut context).cast(),
                call::<F, T>,
            );
        }
        context.1
    }
}

impl<'a> Entity<'a> {
    /// Draw an integer in [0, bound) from this entity's current world gameplay stream.
    pub fn world_random_int(self, bound: i32) -> Option<i32> {
        if bound <= 0 {
            return None;
        }
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, world_random_int))?;
        // SAFETY: the appended slot is size checked and the entity is callback-scoped.
        let value = unsafe { ((&raw const (*api).world_random_int).read())(self.raw, bound) };
        (0..bound).contains(&value).then_some(value)
    }

    /// Damage from a loaded attacker. None means this host lacks the call.
    pub fn hurt_by(self, attacker: i32, damage_type: &str, amount: f32) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, hurt_by))?;
        // SAFETY: the field is size checked and inputs are borrowed.
        Some(unsafe {
            ((&raw const (*api).hurt_by).read())(self.raw, attacker, crate::s(damage_type), amount)
        })
    }

    pub fn remove_effect(self, effect: &str) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, remove_effect))?;
        // SAFETY: the field is size checked and inputs are borrowed.
        Some(unsafe { ((&raw const (*api).remove_effect).read())(self.raw, crate::s(effect)) })
    }

    pub fn broadcast_event(self, event: u8) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, broadcast_event))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        Some(unsafe { ((&raw const (*api).broadcast_event).read())(self.raw, event) })
    }

    pub fn remove_all_effects(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, remove_all_effects))?;
        // SAFETY: the field is size checked and the entity is borrowed.
        Some(unsafe { ((&raw const (*api).remove_all_effects).read())(self.raw) })
    }

    pub fn set_custom_name(self, json: &str) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_custom_name))?;
        // SAFETY: the field is size checked and the inputs are borrowed.
        Some(unsafe { ((&raw const (*api).set_custom_name).read())(self.raw, crate::s(json)) })
    }

    pub fn attribute_value(self, attribute: &str) -> Option<f64> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, attribute_value))?;
        // SAFETY: the field is size checked and inputs are borrowed.
        let value =
            unsafe { ((&raw const (*api).attribute_value).read())(self.raw, crate::s(attribute)) };
        value.is_finite().then_some(value)
    }

    pub fn ticks_frozen(self) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, ticks_frozen))?;
        // SAFETY: the field is size checked and the handle is borrowed.
        let ticks = unsafe { ((&raw const (*api).ticks_frozen).read())(self.raw) };
        (ticks >= 0).then_some(ticks)
    }

    pub fn set_ticks_frozen(self, ticks: i32) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_ticks_frozen))?;
        // SAFETY: the field is size checked and the handle is borrowed.
        Some(unsafe { ((&raw const (*api).set_ticks_frozen).read())(self.raw, ticks) })
    }

    /// Set the amount of the current synchronous pre-mitigation mob hurt callback.
    /// Returns None on older hosts and false outside that callback or for invalid amounts.
    pub fn set_incoming_damage(self, amount: f32) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_incoming_damage))?;
        // SAFETY: the appended field is size checked; the host scopes the active hit.
        Some(unsafe { ((&raw const (*api).set_incoming_damage).read())(amount) })
    }

    /// Native block, entity and border clearance for an absolute box.
    pub fn collision_box_clear(
        self,
        anchor: [f64; 3],
        min: [f64; 3],
        max: [f64; 3],
    ) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, collision_box_clear))?;
        // SAFETY: the appended field is size checked and the entity is borrowed.
        Some(unsafe {
            ((&raw const (*api).collision_box_clear).read())(
                self.raw,
                abi::Vec3(anchor),
                abi::Vec3(min),
                abi::Vec3(max),
            )
        })
    }

    pub fn set_pitch(self, pitch: f32) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_pitch))
        else {
            return false;
        };
        // SAFETY: field is size checked and entity is borrowed.
        unsafe { ((&raw const (*api).set_pitch).read())(self.raw, pitch) }
    }

    pub fn air_supply(self) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, air_supply))?;
        let mut out = 0;
        // SAFETY: field is size checked and the output is writable for this call.
        unsafe { ((&raw const (*api).air_supply).read())(self.raw, &mut out) }.then_some(out)
    }

    pub fn set_air_supply(self, air: i32) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, set_air_supply))
        else {
            return false;
        };
        // SAFETY: field is size checked and entity is borrowed.
        unsafe { ((&raw const (*api).set_air_supply).read())(self.raw, air) }
    }

    pub fn navigation_state(self) -> Option<abi::NavigationState> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, navigation_state))?;
        let mut out = abi::NavigationState::default();
        // SAFETY: field is size checked and the output is writable for this call.
        unsafe { ((&raw const (*api).navigation_state).read())(self.raw, &mut out) }.then_some(out)
    }

    pub fn perception_state(self) -> Option<abi::EntityPerceptionState> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, perception_state))?;
        let mut state = abi::EntityPerceptionState::default();
        // SAFETY: the appended field is size checked and the entity and output are borrowed.
        unsafe { ((&raw const (*api).perception_state).read())(self.raw, &mut state) }
            .then_some(state)
    }

    pub fn combat_random_int(self, bound: i32) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, combat_random_int))?;
        // SAFETY: the entity is borrowed for the active callback.
        let value = unsafe { ((&raw const (*api).combat_random_int).read())(self.raw, bound) };
        (0..bound).contains(&value).then_some(value)
    }

    pub fn combat_random_float(self) -> Option<f32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, combat_random_float))?;
        // SAFETY: the entity is borrowed for the active callback.
        let value = unsafe { ((&raw const (*api).combat_random_float).read())(self.raw) };
        (0.0..1.0).contains(&value).then_some(value)
    }

    pub fn combat_random_gaussian(self) -> Option<f64> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            combat_random_gaussian
        ))?;
        // SAFETY: the entity is borrowed for the active callback.
        let value = unsafe { ((&raw const (*api).combat_random_gaussian).read())(self.raw) };
        value.is_finite().then_some(value)
    }

    /// Whether the living entity's dominant arm is right. The other arm is left.
    pub fn is_right_handed(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, dominant_arm))?;
        // SAFETY: the appended field is size checked and the entity is borrowed.
        match unsafe { ((&raw const (*api).dominant_arm).read())(self.raw) } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn projectile_owner(self) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, projectile_owner))?;
        // SAFETY: the field is size checked and the handle is borrowed.
        let id = unsafe { ((&raw const (*api).projectile_owner).read())(self.raw) };
        (id >= 0).then_some(id)
    }

    /// Persistent native owner reference, independent of whether the owner is loaded.
    /// Returns None for ownerless projectiles and older hosts.
    pub fn projectile_owner_uuid(self) -> Option<[u8; 16]> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, projectile_owner_uuid))?;
        let mut uuid = [0; 16];
        // SAFETY: the appended field is size checked and both handles are borrowed.
        unsafe { ((&raw const (*api).projectile_owner_uuid).read())(self.raw, &raw mut uuid) }
            .then_some(uuid)
    }

    /// Whether this is a native projectile, including ownerless projectiles.
    pub fn is_projectile(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_projectile))?;
        // SAFETY: the field is size checked and the handle is borrowed.
        Some(unsafe { ((&raw const (*api).is_projectile).read())(self.raw) })
    }

    /// Roll a native entity loot table in the current damage context and drop its results.
    /// Returns true only when at least one nonempty stack was dropped.
    pub fn drop_damage_loot(self, table: &str, damage_type: &str) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, drop_damage_loot))?;
        // SAFETY: field size checked; entity and strings are borrowed during this call.
        Some(unsafe {
            ((&raw const (*api).drop_damage_loot).read())(
                self.raw,
                abi::Str::new(table.as_bytes()),
                abi::Str::new(damage_type.as_bytes()),
            )
        })
    }

    /// Native position recorded at the start of the entity's last movement tick.
    pub fn previous_position(self) -> Option<[f64; 3]> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, previous_position))?;
        let mut position = abi::Vec3::default();
        // SAFETY: the field is size checked, entity borrowed, and output local.
        unsafe { ((&raw const (*api).previous_position).read())(self.raw, &raw mut position) }
            .then_some(position.0)
    }

    /// Native yaw in degrees, sampled with the previous movement position.
    pub fn previous_yaw(self) -> Option<f32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, previous_yaw))?;
        let mut yaw = 0.;
        // SAFETY: the field is size checked, entity borrowed, and output local.
        unsafe { ((&raw const (*api).previous_yaw).read())(self.raw, &raw mut yaw) }.then_some(yaw)
    }

    /// Set native movement collision on a loaded mob, including vanilla mobs.
    /// Players and non-mob entities are rejected. None on an older host.
    pub fn set_mob_collision_disabled(self, disabled: bool) -> Option<bool> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            set_mob_collision_disabled
        ))?;
        // SAFETY: the appended field is size checked and the entity is borrowed.
        Some(unsafe { ((&raw const (*api).set_mob_collision_disabled).read())(self.raw, disabled) })
    }

    /// Whether the entity is an attackable living target, or None on an older host.
    pub fn is_attackable(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_attackable))?;
        // SAFETY: the appended field is present and the entity is borrowed.
        Some(unsafe { ((&raw const (*api).is_attackable).read())(self.raw) })
    }

    /// Native hit selection eligibility, including nonliving entities and excluding spectators.
    pub fn is_pickable(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, is_pickable))?;
        // SAFETY: the appended field is present and the entity is borrowed.
        Some(unsafe { ((&raw const (*api).is_pickable).read())(self.raw) })
    }

    /// Whether the entity can freeze, or None if the host lacks the extension.
    pub fn can_freeze(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, can_freeze))?;
        // SAFETY: the field is size checked and the handle is borrowed.
        Some(unsafe { ((&raw const (*api).can_freeze).read())(self.raw) })
    }

    /// The shulker bullet's loaded target id, if any.
    pub fn shulker_bullet_target(self) -> Option<i32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, shulker_bullet_target))?;
        // SAFETY: the field is size checked and the handle is borrowed.
        let id = unsafe { ((&raw const (*api).shulker_bullet_target).read())(self.raw) };
        (id >= 0).then_some(id)
    }

    /// Namespaced item ID: 0–35 main inventory, 36–39 armor (feet to head),
    /// 40 offhand. None for empty slots, invalid slots, nonplayers or older hosts.
    pub fn player_inventory_item(self, slot: u32) -> Option<String> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_inventory_item))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is size checked, and the borrowed entity and sink live for the call.
        if !unsafe { ((&raw const (*api).player_inventory_item).read())(self.raw, slot, sink) } {
            return None;
        }
        String::from_utf8(data).ok()
    }

    /// Java named-root stack NBT for a nonempty player inventory slot.
    pub fn player_inventory_stack(self, slot: u32) -> Option<Vec<u8>> {
        let api = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            player_inventory_stack
        ))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the field is size checked, and the borrowed entity and sink live for the call.
        unsafe { ((&raw const (*api).player_inventory_stack).read())(self.raw, slot, sink) }
            .then_some(data)
    }

    pub fn player_fall_flying(self) -> Option<bool> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_fall_flying))?;
        // SAFETY: size checked; entity is borrowed.
        Some(unsafe { ((&raw const (*api).player_fall_flying).read())(self.raw) })
    }

    pub fn set_player_fall_flying(self, flying: bool) -> bool {
        let Some(api) = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            set_player_fall_flying
        )) else {
            return false;
        };
        // SAFETY: size checked; entity is borrowed.
        unsafe { ((&raw const (*api).set_player_fall_flying).read())(self.raw, flying) }
    }

    pub fn player_flight_boost(self, ticks: u32) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_flight_boost))
        else {
            return false;
        };
        // SAFETY: size checked; entity is borrowed.
        unsafe { ((&raw const (*api).player_flight_boost).read())(self.raw, ticks) }
    }

    pub fn player_selected_slot(self) -> Option<u32> {
        let api = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_selected_slot))?;
        // SAFETY: size checked; entity is borrowed.
        u32::try_from(unsafe { ((&raw const (*api).player_selected_slot).read())(self.raw) }).ok()
    }

    pub fn can_move_by(self, delta: [f64; 3]) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, can_move_by))
        else {
            return false;
        };
        // SAFETY: size checked; entity is borrowed.
        unsafe { ((&raw const (*api).can_move_by).read())(self.raw, abi::Vec3(delta)) }
    }

    pub fn player_item_ready(self, item: &str, ticks: u32) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_item_cooldown))
        else {
            return false;
        };
        // SAFETY: size checked; entity and item are borrowed.
        unsafe {
            ((&raw const (*api).player_item_cooldown).read())(
                self.raw,
                abi::Str::new(item.as_bytes()),
                ticks,
            )
        }
    }

    pub fn player_damage_held_item(self, amount: u32) -> bool {
        let Some(api) = self.api.upto(std::mem::offset_of!(
            abi::EntitiesV1,
            player_damage_held_item
        )) else {
            return false;
        };
        // SAFETY: size checked; entity is borrowed.
        unsafe { ((&raw const (*api).player_damage_held_item).read())(self.raw, amount) }
    }

    /// Record use of the native blocking item and optionally apply durability
    /// wear. Returns false if the original stack is no longer blocking.
    pub fn player_damage_blocking_item(self, wear: u32) -> bool {
        let Some(table) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, damage_blocking_item))
        else {
            return false;
        };
        // SAFETY: the table field and the borrowed entity are live for the call.
        unsafe { ((&raw const (*table).damage_blocking_item).read())(self.raw, wear) }
    }

    pub fn player_reset_attack(self) -> bool {
        let Some(api) = self
            .api
            .upto(std::mem::offset_of!(abi::EntitiesV1, player_reset_attack))
        else {
            return false;
        };
        // SAFETY: size checked; entity is borrowed.
        unsafe { ((&raw const (*api).player_reset_attack).read())(self.raw) }
    }

    /// Apply damage without an attacker. Requires [EntitiesExtension::Damage].
    pub fn hurt(self, damage_type: &str, amount: f32) -> bool {
        if Entities(self.api)
            .require_extension(EntitiesExtension::Damage)
            .is_err()
        {
            return false;
        }
        // SAFETY: the table contains the appended field and both inputs live for the call.
        unsafe {
            ((&raw const (*self.api.ptr).hurt).read())(
                self.raw,
                abi::Str::new(damage_type.as_bytes()),
                amount,
            )
        }
    }

    /// The player represented by this borrowed entity, if there is one.
    /// Requires `EntitiesExtension::Player`.
    pub fn as_player(self) -> Option<crate::Player<'a>> {
        if Entities(self.api)
            .require_extension(EntitiesExtension::Player)
            .is_err()
        {
            return None;
        }
        // SAFETY: the table contains the field and the handle is borrowed for 'a.
        let raw = unsafe { ((&raw const (*self.api.ptr).as_player).read())(self.raw) };
        (!raw.0.is_null()).then_some(crate::Player {
            raw,
            _call: PhantomData,
        })
    }

    pub(crate) const fn raw(self) -> abi::EntityRef {
        self.raw
    }
}

impl Entities {
    /// Spawn a vanilla projectile with a loaded owner; shulker bullets require a target.
    pub fn spawn_projectile(
        self,
        world: World<'_>,
        kind: &str,
        owner: i32,
        target: Option<i32>,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Option<i32> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::EntitiesV1, spawn_projectile))?;
        // SAFETY: the field is size checked and all inputs are borrowed.
        let id = unsafe {
            ((&raw const (*api).spawn_projectile).read())(
                world.raw(),
                crate::s(kind),
                owner,
                target.unwrap_or(-1),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        };
        (id >= 0).then_some(id)
    }
}

#[derive(Clone, Copy)]
pub struct DimensionDestinations(&'static abi::DimensionDestinationsV1);

pub fn require_dimension_destinations() -> Result<DimensionDestinations, InterfaceUnavailable> {
    // SAFETY: require the whole published table.
    unsafe { crate::require_interface(abi::DIMENSION_DESTINATIONS, 1) }.map(DimensionDestinations)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimensionDestination {
    pub shared_spawn: Pos,
    pub min_y: i32,
    /// Exclusive build height.
    pub max_y: i32,
    pub border: DimensionBorder,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DimensionBorder {
    bounds: [f64; 4],
}

impl DimensionBorder {
    /// West, north, east and south in block coordinates. East and south are exclusive.
    pub const fn bounds(self) -> [f64; 4] {
        self.bounds
    }

    /// Distance to the nearest edge. Negative outside the border.
    pub fn distance(self, x: f64, z: f64) -> f64 {
        let [west, north, east, south] = self.bounds;
        (x - west).min(z - north).min(east - x).min(south - z)
    }

    /// Clamp X and Z inside the border, preserving Y.
    pub fn clamp(self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let [west, north, east, south] = self.bounds;
        [
            x.clamp(west, east.next_down()),
            y,
            z.clamp(north, south.next_down()),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonalRespawn {
    pub dimension: String,
    pub position: Pos,
}

impl DimensionDestinations {
    /// Query an exact active dimension without loading any chunk.
    pub fn destination(self, dimension: &str) -> Option<DimensionDestination> {
        let mut info = abi::DimensionDestinationInfo::default();
        // SAFETY: the identifier and output are borrowed for the call.
        if !unsafe { (self.0.destination)(crate::s(dimension), &mut info) } {
            return None;
        }
        let [west, north, east, south] = info.border;
        if !(info.border.into_iter().all(f64::is_finite) && west < east && north < south) {
            return None;
        }
        Some(DimensionDestination {
            shared_spawn: info.shared_spawn,
            min_y: info.min_y,
            max_y: info.max_y,
            border: DimensionBorder {
                bounds: info.border,
            },
        })
    }

    /// Read the stored bed, anchor or forced point in an active dimension.
    /// This does not load the chunk, search for an arrival position or use an anchor charge.
    pub fn personal_respawn(self, player: crate::Player<'_>) -> Option<PersonalRespawn> {
        let mut position = Pos::default();
        let mut dimension = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut dimension).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the player, output and sink are borrowed for the call.
        if !unsafe { (self.0.personal_respawn)(player.raw, &mut position, sink) } {
            return None;
        }
        Some(PersonalRespawn {
            dimension: String::from_utf8(dimension).ok()?,
            position,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimension_border_distance_and_clamp_respect_offset_exclusive_edges() {
        let border = DimensionBorder {
            bounds: [-10.0, 40.0, 10.0, 60.0],
        };
        assert_eq!(border.distance(0.0, 50.0), 10.0);
        assert_eq!(border.distance(-12.0, 55.0), -2.0);
        assert_eq!(border.clamp([-10.0, 70.0, 40.0]), [-10.0, 70.0, 40.0]);
        let [x, y, z] = border.clamp([10.0, 70.0, 62.0]);
        assert!(9.999 < x && x < 10.0);
        assert!(59.999 < z && z < 60.0);
        assert_eq!(y, 70.0);
    }

    #[test]
    fn player_activity_requires_the_appended_field_and_preserves_flags() {
        unsafe extern "C" fn query(raw: abi::EntityRef, out: *mut abi::PlayerActivity) -> bool {
            if raw.is_null() {
                return false;
            }
            // SAFETY: the SDK supplies a writable output for the call.
            unsafe {
                out.write(abi::PlayerActivity {
                    burning: true,
                    sprinting: false,
                    mining: true,
                });
            }
            true
        }
        let mut table = std::mem::MaybeUninit::<abi::EntitiesV1>::uninit();
        let offset = std::mem::offset_of!(abi::EntitiesV1, player_activity);
        // SAFETY: only the initialized field is read by the SDK.
        unsafe { (&raw mut (*table.as_mut_ptr()).player_activity).write(query) };
        let raw = (&raw const offset).cast();
        for size in [offset, size_of::<abi::EntitiesV1>()] {
            let api = InterfacePrefix {
                ptr: table.as_ptr(),
                size,
            };
            let entity = Entity {
                raw,
                api,
                scope: PhantomData,
            };
            let supported = size > offset;
            assert_eq!(
                Entities(api)
                    .require_extension(EntitiesExtension::PlayerActivity)
                    .is_ok(),
                supported
            );
            assert_eq!(
                entity.player_activity(),
                supported.then_some(abi::PlayerActivity {
                    burning: true,
                    sprinting: false,
                    mining: true,
                })
            );
            assert_eq!(
                Entity {
                    raw: std::ptr::null(),
                    ..entity
                }
                .player_activity(),
                None
            );
        }
    }

    #[test]
    fn entity_visitor_panic_resumes_only_after_host_returns() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static RETURNED: AtomicBool = AtomicBool::new(false);

        unsafe extern "C" fn lookup(
            _: abi::WorldRef,
            id: i32,
            ctx: *mut c_void,
            visit: unsafe extern "C" fn(*mut c_void, abi::EntityRef),
        ) -> bool {
            if id == 0 {
                return false;
            }
            // SAFETY: the SDK supplies its live visitor context; the test ignores the entity.
            unsafe { visit(ctx, std::ptr::null()) };
            RETURNED.store(true, Ordering::SeqCst);
            true
        }

        let mut table = std::mem::MaybeUninit::<abi::EntitiesV1>::uninit();
        let size = std::mem::offset_of!(abi::EntitiesV1, with_entity) + size_of::<usize>();
        // SAFETY: initialize the fields used by the lookup; no full table reference is made.
        unsafe {
            (&raw mut (*table.as_mut_ptr()).size).write(size);
            (&raw mut (*table.as_mut_ptr()).with_entity).write(lookup);
        }
        let entities = Entities(InterfacePrefix {
            ptr: table.as_ptr(),
            size,
        });
        assert_eq!(entities.with_raw_entity(std::ptr::null(), 0, |_| 7), None);
        assert_eq!(
            entities.with_raw_entity(std::ptr::null(), 1, |_| 7),
            Some(7)
        );
        RETURNED.store(false, Ordering::SeqCst);
        let panic = catch_unwind(AssertUnwindSafe(|| {
            entities.with_raw_entity(std::ptr::null(), 1, |_| panic!("visitor failed"))
        }));
        assert!(panic.is_err());
        assert!(RETURNED.load(Ordering::SeqCst));
    }

    #[test]
    fn display_name_is_unavailable_on_older_hosts() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EntitiesV1, display_name),
        };
        let entity = Entity {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::Arthropod)
                .is_ok()
        );
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::DisplayName)
                .is_err()
        );
        assert_eq!(entity.display_name(), None);
    }

    #[test]
    fn world_random_int_checks_prefix_and_exclusive_bound() {
        unsafe extern "C" fn roll(_: abi::EntityRef, bound: i32) -> i32 {
            match bound {
                18 => 17,
                1 => 1,
                _ => -1,
            }
        }
        let mut table = std::mem::MaybeUninit::<abi::EntitiesV1>::uninit();
        // SAFETY: the test initializes and reads only the appended function pointer.
        unsafe { (&raw mut (*table.as_mut_ptr()).world_random_int).write(roll) };
        let mut entity = Entity {
            raw: std::ptr::null(),
            api: InterfacePrefix {
                ptr: table.as_ptr(),
                size: std::mem::offset_of!(abi::EntitiesV1, world_random_int),
            },
            scope: PhantomData,
        };
        assert_eq!(entity.world_random_int(18), None);
        assert!(
            Entities(entity.api)
                .require_extension(EntitiesExtension::WorldRandom)
                .is_err()
        );
        entity.api.size = std::mem::size_of::<abi::EntitiesV1>();
        assert!(
            Entities(entity.api)
                .require_extension(EntitiesExtension::WorldRandom)
                .is_ok()
        );
        assert_eq!(entity.world_random_int(18), Some(17));
        assert_eq!(entity.world_random_int(1), None);
        assert_eq!(entity.world_random_int(0), None);
    }

    #[test]
    fn floating_ticks_extension_checks_prefix_and_forwards_result() {
        unsafe extern "C" fn reset(raw: abi::EntityRef) -> bool {
            !raw.is_null()
        }
        let mut table = std::mem::MaybeUninit::<abi::EntitiesV1>::uninit();
        // SAFETY: the test initializes and reads only the appended function pointer.
        unsafe { (&raw mut (*table.as_mut_ptr()).reset_player_floating_ticks).write(reset) };
        let mut entity = Entity {
            raw: std::ptr::null(),
            api: InterfacePrefix {
                ptr: table.as_ptr(),
                size: std::mem::offset_of!(abi::EntitiesV1, reset_player_floating_ticks),
            },
            scope: PhantomData,
        };
        assert!(
            Entities(entity.api)
                .require_extension(EntitiesExtension::PlayerFloatingTicks)
                .is_err()
        );
        assert!(!entity.reset_player_floating_ticks());
        entity.api.size = std::mem::size_of::<abi::EntitiesV1>();
        assert!(
            Entities(entity.api)
                .require_extension(EntitiesExtension::PlayerFloatingTicks)
                .is_ok()
        );
        assert!(!entity.reset_player_floating_ticks());
        entity.raw = std::ptr::dangling::<std::ffi::c_void>();
        assert!(entity.reset_player_floating_ticks());
    }

    #[test]
    fn original_entity_table_rejects_appended_calls() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: abi::ENTITIES_V1_BASE_SIZE,
        };
        let entity = Entity {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert_eq!(entity.id(), 0);
        assert_eq!(entity.flags(), 0);
        entity.move_by([1.0; 3]);
        entity.set_position([2.0; 3]);
        assert!(!entity.teleport_with_passengers([2.0; 3], 128, |_| unreachable!()));
        assert!(entity.body().is_none());
        entity.reset_fall_distance();
        assert!(!entity.add_effect("minecraft:slowness", 20, 0, false, true));
        assert_eq!(entity.step_height(), None);
        assert!(!entity.has_indirect_passenger(1));
        assert_eq!(entity.data("test"), None);
        assert!(!entity.set_data("test", &[1]));
        assert!(!entity.may_build());
        entity.set_step_height(1.0);
        assert!(!entity.discard());
        assert!(!entity.start_riding(1, false));
        assert!(!entity.stop_riding());
        assert_eq!(entity.vehicle(), None);
        assert_eq!(
            Entities(api).with_raw_entity(std::ptr::null(), 1, |_| 5),
            None
        );
    }

    #[test]
    fn inventory_queries_are_unavailable_on_old_hosts() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EntitiesV1, player_inventory_item),
        };
        let entity = Entity {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert_eq!(entity.player_inventory_item(0), None);
        assert_eq!(entity.player_inventory_stack(40), None);
        assert_eq!(entity.player_fall_flying(), None);
        assert!(!entity.set_player_fall_flying(true));
        assert!(!entity.player_flight_boost(40));
        assert_eq!(entity.player_selected_slot(), None);
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::PlayerInventory)
                .is_err()
        );
    }

    #[test]
    fn flight_and_sword_calls_are_unavailable_on_inventory_only_hosts() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EntitiesV1, player_fall_flying),
        };
        let entity = Entity {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert_eq!(entity.player_fall_flying(), None);
        assert!(!entity.set_player_fall_flying(true));
        assert!(!entity.player_flight_boost(40));
        assert_eq!(entity.player_selected_slot(), None);
        assert!(!entity.can_move_by([1.0, 0.0, 0.0]));
        assert!(!entity.player_item_ready("minecraft:iron_sword", 50));
        assert!(!entity.player_damage_held_item(1));
        assert!(!entity.player_reset_attack());
        assert_eq!(entity.broadcast_event(35), None);
        assert_eq!(entity.remove_all_effects(), None);
        assert_eq!(entity.set_custom_name(r#"{"text":"Ivy"}"#), None);
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::PlayerFlight)
                .is_err()
        );
    }

    #[test]
    fn entity_event_extension_is_unavailable_on_attackable_only_hosts() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EntitiesV1, broadcast_event),
        };
        let entity = Entity {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::Attackable)
                .is_ok()
        );
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::EntityEvents)
                .is_err()
        );
        assert_eq!(entity.broadcast_event(35), None);
        assert_eq!(entity.remove_all_effects(), None);
        assert_eq!(entity.set_custom_name(r#"{"text":"Ivy"}"#), None);
    }

    #[test]
    fn combat_calls_are_unavailable_on_old_hosts() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EntitiesV1, hurt_by),
        };
        let entity = Entity {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert_eq!(entity.hurt_by(1, "minecraft:mob_attack", 1.0), None);
        assert_eq!(entity.remove_effect("minecraft:poison"), None);
        assert_eq!(entity.attribute_value("minecraft:armor"), None);
        assert_eq!(entity.ticks_frozen(), None);
        assert_eq!(entity.set_ticks_frozen(20), None);
        assert_eq!(entity.projectile_owner(), None);
        assert_eq!(entity.projectile_owner_uuid(), None);
        assert_eq!(entity.is_projectile(), None);
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::Projectiles)
                .is_err()
        );
    }

    #[test]
    fn on_ground_spawn_position_extension_requires_appended_slot() {
        let old_size = std::mem::offset_of!(abi::EntitiesV1, on_ground_spawn_position);
        let old = Entities(InterfacePrefix {
            ptr: std::ptr::null(),
            size: old_size,
        });
        assert!(old.require_extension(EntitiesExtension::Arthropod).is_ok());
        assert!(
            old.require_extension(EntitiesExtension::OnGroundSpawnPosition)
                .is_err()
        );
        let current = Entities(InterfacePrefix {
            ptr: std::ptr::null(),
            size: size_of::<abi::EntitiesV1>(),
        });
        assert!(
            current
                .require_extension(EntitiesExtension::OnGroundSpawnPosition)
                .is_ok()
        );
    }

    #[test]
    fn pickable_extension_requires_appended_slot() {
        let previous = Entities(InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EntitiesV1, is_pickable),
        });
        assert!(
            previous
                .require_extension(EntitiesExtension::OnGroundSpawnPosition)
                .is_ok()
        );
        assert!(
            previous
                .require_extension(EntitiesExtension::Pickable)
                .is_err()
        );
        let current = Entities(InterfacePrefix {
            ptr: std::ptr::null(),
            size: size_of::<abi::EntitiesV1>(),
        });
        assert!(
            current
                .require_extension(EntitiesExtension::Pickable)
                .is_ok()
        );
    }

    #[test]
    fn freeze_and_target_queries_are_unavailable_on_old_hosts() {
        let api = InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::EntitiesV1, can_freeze),
        };
        let entity = Entity {
            raw: std::ptr::null(),
            api,
            scope: PhantomData,
        };
        assert_eq!(entity.can_freeze(), None);
        assert_eq!(entity.shulker_bullet_target(), None);
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::CanFreeze)
                .is_err()
        );
        assert!(
            Entities(api)
                .require_extension(EntitiesExtension::ShulkerBulletTarget)
                .is_err()
        );
    }
}
