//! Persistent, selectable nonliving entities on the stock interaction carrier.

use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    guard, require_interface,
};

#[derive(Clone, Copy)]
pub struct Actors(&'static abi::NativeEntitiesV1);

/// Persistent inventory preimage and replacement for a journaled actor spawn.
pub enum SpawnSource<'a> {
    /// Debit one or more main inventory or offhand slots.
    Player {
        player: Entity<'a>,
        slots: &'a [crate::player_transactions::SlotEdit<'a>],
    },
    /// Debit a registered and already persisted saved-data owner.
    Archive {
        key: crate::saved_data::Key,
        expected: &'a [u8],
        replacement: &'a [u8],
    },
    /// Debit a mod block entity's opaque inventory.
    Block(crate::player_transactions::BlockEntityEdit<'a>),
}

#[derive(Clone, Copy)]
pub struct JournaledData(&'static abi::NativeEntitiesV1JournaledData);

impl JournaledData {
    /// Exchange inventory ownership between a durable registered archive and
    /// the actor's opaque payload. The caller plans both exact replacements
    /// and must not write either owner separately.
    pub fn set_data(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        uuid: [u8; 16],
        payload: PayloadEdit<'_>,
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(payload.expected),
            replacement: abi::Str::new(payload.replacement),
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: both handles, descriptors and borrowed byte slices live for this call.
        unsafe {
            (self.0.set_data_journaled)(
                world.raw(),
                actor.raw(),
                &raw const uuid,
                &raw const payload,
                &raw const archive,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct Leashes(InterfacePrefix<abi::ActorLeashesV1>);

pub type OnLeashShear = fn(saved: &[u8], holder_uuid: [u8; 16], knot: Option<abi::Pos>) -> bool;

static SHEAR_CALLBACK: OnceLock<OnLeashShear> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Controls(&'static abi::ActorControlsV1);

#[derive(Clone, Copy)]
pub struct RiderTransaction(&'static abi::ActorRiderTransactionV1);

pub fn require_rider_transaction() -> Result<RiderTransaction, InterfaceUnavailable> {
    // SAFETY: the complete table is published under this interface name/version.
    unsafe { require_interface(abi::ACTOR_RIDER_TRANSACTION, 1) }.map(RiderTransaction)
}

impl RiderTransaction {
    /// Commit a native actor payload and its sole, directly mounted registered mob state.
    pub fn compare(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        rider: Entity<'_>,
        actor_data: PayloadEdit<'_>,
        rider_data: PayloadEdit<'_>,
    ) -> bool {
        // SAFETY: the handles and exact preimage/replacement slices are borrowed for this call.
        unsafe {
            (self.0.compare)(
                world.raw(),
                actor.raw(),
                rider.raw(),
                abi::Str::new(actor_data.expected),
                abi::Str::new(actor_data.replacement),
                abi::Str::new(rider_data.expected),
                abi::Str::new(rider_data.replacement),
            )
        }
    }
}

/// Include actor-owned persistent data, such as a cargo page, in the mounted edit.
#[derive(Clone, Copy)]
pub struct RiderDataTransaction(&'static abi::ActorRiderTransactionV1Data);

pub fn require_rider_data_transaction() -> Result<RiderDataTransaction, InterfaceUnavailable> {
    // SAFETY: the interface size check requires the complete appended table.
    unsafe { require_interface(abi::ACTOR_RIDER_TRANSACTION, 1) }.map(RiderDataTransaction)
}

impl RiderDataTransaction {
    pub fn compare(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        rider: Entity<'_>,
        actor_data: Option<PayloadEdit<'_>>,
        rider_data: PayloadEdit<'_>,
        edits: &[DataEdit<'_>],
    ) -> bool {
        if edits.len() > 32
            || edits.iter().any(|edit| {
                edit.expected.is_some_and(<[u8]>::is_empty)
                    || edit.replacement.is_some_and(<[u8]>::is_empty)
            })
        {
            return false;
        }
        let payload = |edit: PayloadEdit<'_>| abi::ActorPayloadEdit {
            expected: abi::Str::new(edit.expected),
            replacement: abi::Str::new(edit.replacement),
        };
        let actor_data = actor_data.map(payload);
        let rider_data = payload(rider_data);
        let raw: Vec<_> = edits
            .iter()
            .map(|edit| abi::ActorDataEdit {
                key: abi::Str::new(edit.key.as_bytes()),
                expected: edit.expected.map_or(abi::Str::EMPTY, abi::Str::new),
                replacement: edit.replacement.map_or(abi::Str::EMPTY, abi::Str::new),
            })
            .collect();
        // SAFETY: every descriptor and both entities remain borrowed for the call.
        unsafe {
            (self.0.compare_with_data)(
                world.raw(),
                actor.raw(),
                rider.raw(),
                actor_data
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                &raw const rider_data,
                raw.as_ptr(),
                raw.len(),
            )
        }
    }
}

pub fn require_controls() -> Result<Controls, InterfaceUnavailable> {
    // SAFETY: this is the registered actor controls table.
    unsafe { require_interface(abi::ACTOR_CONTROLS, 1) }.map(Controls)
}

impl Controls {
    /// AI or another mod can submit the same key bits as a player. The
    /// actor's owning mod must still validate the selected helm/seat.
    pub fn submit(self, actor: Entity<'_>, rider: Entity<'_>, keys: i32) -> bool {
        // SAFETY: both entities are borrowed for this call.
        unsafe { (self.0.submit)(actor.raw(), rider.raw(), keys) }
    }

    /// Read native player keys or the NPC's current submitted frame.
    pub fn input(self, actor: Entity<'_>, rider: Entity<'_>) -> Option<i32> {
        // SAFETY: both entities are borrowed for this call.
        let keys = unsafe { (self.0.input)(actor.raw(), rider.raw()) };
        (keys >= 0).then_some(keys)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeashHolder {
    Unbound,
    Expired,
    Entity(i32),
}

impl LeashHolder {
    fn from_raw(raw: i32) -> Option<Self> {
        match raw {
            abi::LEASH_NONE => Some(Self::Unbound),
            abi::LEASH_EXPIRED => Some(Self::Expired),
            id if id > 0 => Some(Self::Entity(id)),
            _ => None,
        }
    }

    fn raw(self) -> i32 {
        match self {
            Self::Unbound => abi::LEASH_NONE,
            Self::Expired => abi::LEASH_EXPIRED,
            Self::Entity(id) if id > 0 => id,
            Self::Entity(_) => abi::LEASH_INVALID,
        }
    }
}

pub fn require_leashes() -> Result<Leashes, InterfaceUnavailable> {
    // SAFETY: this is the registered actor leash table.
    unsafe {
        InterfacePrefix::require(
            abi::ACTOR_LEASHES,
            1,
            std::mem::offset_of!(abi::ActorLeashesV1, fence_actors),
        )
    }
    .map(Leashes)
}

impl Leashes {
    pub fn require_fence_actions(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ActorLeashesV1,
                attach_fence_exact
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:actor_leashes.fence_actions",
                version: 1,
            })
    }

    pub fn require_shear(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, on_shear))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:actor_leashes.on_shear",
                version: 1,
            })
    }

    /// Register after the actor kind. True clears its saved record as the native
    /// link is cut. Return false to leave both intact. This callback must not
    /// block or call the host.
    pub fn on_shear(
        self,
        registry: &mut Registry<'_>,
        key: &str,
        callback: OnLeashShear,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, on_shear))
            .ok_or(RegistrationError::InvalidDefinition)?;
        SHEAR_CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table reaches this slot and the key and registry are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).on_shear).read())(
                registry.reg,
                abi::Str::from(key),
                dispatch_leash_shear,
            )
        })
    }

    /// Live native connection, independent of the mod's saved rope target.
    pub fn holder(self, actor: Entity<'_>) -> Option<LeashHolder> {
        // SAFETY: the actor is borrowed for this call.
        LeashHolder::from_raw(unsafe { ((&raw const (*self.0.ptr).holder).read())(actor.raw()) })
    }

    pub fn attach(self, actor: Entity<'_>, expected: LeashHolder, holder: i32) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe { ((&raw const (*self.0.ptr).attach).read())(actor.raw(), expected.raw(), holder) }
    }

    pub fn attach_fence(self, actor: Entity<'_>, expected: LeashHolder, pos: abi::Pos) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).attach_fence).read())(actor.raw(), expected.raw(), pos)
        }
    }

    /// Attach at the active post, requiring the supplied knot if present.
    /// Optional entity data is published with the live transfer. Returns the canonical knot ID.
    pub fn attach_fence_exact(
        self,
        actor: Entity<'_>,
        expected: LeashHolder,
        pos: abi::Pos,
        knot: Option<i32>,
        saved: Option<(&str, &[u8])>,
    ) -> Option<i32> {
        let table = self.0.upto(std::mem::offset_of!(
            abi::ActorLeashesV1,
            attach_fence_exact
        ))?;
        if knot.is_some_and(|id| id <= 0) {
            return None;
        }
        let (key, data) = saved.map_or((abi::Str::EMPTY, abi::Str::EMPTY), |(key, data)| {
            (abi::Str::new(key.as_bytes()), abi::Str::new(data))
        });
        // SAFETY: the table reaches this slot and all handles and bytes are borrowed.
        let id = unsafe {
            ((&raw const (*table).attach_fence_exact).read())(
                actor.raw(),
                expected.raw(),
                pos,
                knot.unwrap_or(abi::LEASH_NONE),
                key,
                data,
            )
        };
        (id > 0).then_some(id)
    }

    pub fn detach(self, actor: Entity<'_>, expected: LeashHolder, drop_lead: bool) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).detach).read())(actor.raw(), expected.raw(), drop_lead)
        }
    }

    /// Snapshot the exact fence knot and nearby actors held by it or the player.
    pub fn fence_actors(
        self,
        player: Entity<'_>,
        pos: abi::Pos,
        reach: f64,
    ) -> Option<(Option<i32>, Vec<i32>)> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, fence_actors))?;
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, id: u64, _: abi::Str) {
            // SAFETY: the caller owns the Vec and borrows it for this call.
            unsafe { (&mut *ctx.cast::<Vec<i32>>()).push(id as i32) };
        }
        let mut actors = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut actors).cast(),
            put: collect,
        };
        // SAFETY: the table reaches this slot and the player and sink are borrowed.
        let knot =
            unsafe { ((&raw const (*table).fence_actors).read())(player.raw(), pos, reach, sink) };
        (knot >= 0).then_some(((knot > 0).then_some(knot), actors))
    }

    /// True claims the click for native transfer. False leaves the world untouched.
    /// During a pre-use ray callback for this player and post, this replaces the
    /// native fence leash fallback while leaving other item use available.
    pub fn bind_fence_mobs(self, player: Entity<'_>, pos: abi::Pos, knot: Option<i32>) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(abi::ActorLeashesV1, bind_fence_mobs))
        else {
            return false;
        };
        // SAFETY: the table reaches this slot and the player is borrowed.
        unsafe {
            ((&raw const (*table).bind_fence_mobs).read())(
                player.raw(),
                pos,
                knot.unwrap_or(abi::LEASH_NONE),
            )
        }
    }
}

unsafe extern "C" fn dispatch_leash_shear(
    saved: abi::Str,
    holder_uuid: *const [u8; 16],
    knot: *const abi::Pos,
) -> bool {
    guard("actor leash shear", false, || {
        // SAFETY: the host borrows the UUID, optional knot and NBT through the callback.
        let (Some(callback), Some(uuid)) = (SHEAR_CALLBACK.get(), unsafe { holder_uuid.as_ref() })
        else {
            return false;
        };
        // SAFETY: the remaining callback arguments share the UUID's lifetime.
        let (saved, knot) = unsafe { (saved.bytes(), knot.as_ref().copied()) };
        callback(saved, *uuid, knot)
    })
}

#[derive(Clone, Copy)]
pub struct ActorKind(u64);

#[derive(Clone, Copy)]
pub struct StagedActorDebit(&'static abi::StagedActorSpawnV1Debit);

pub fn require_staged_actor_debit() -> Result<StagedActorDebit, InterfaceUnavailable> {
    // SAFETY: require the complete appended debit table.
    unsafe { require_interface(abi::STAGED_ACTOR_SPAWN, 1) }.map(StagedActorDebit)
}

impl StagedActorDebit {
    /// Spend one item from the actual hand and durably publish the actor.
    /// The host preserves the stack in creative mode.
    pub fn spawn(
        self,
        world: World<'_>,
        player: Entity<'_>,
        stack: &mut crate::interaction::Stack<'_>,
        kind: ActorKind,
        settings: &Spawn<'_>,
    ) -> bool {
        let Some(expected) = stack.read() else {
            return false;
        };
        let spawn = settings.raw(world, kind);
        // SAFETY: the handles, request and expected stack image are borrowed for this call.
        unsafe {
            (self.0.debit_spawn)(
                &raw const spawn,
                player.raw(),
                stack.raw(),
                abi::Str::new(&expected),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct StagedActorPair(&'static abi::StagedActorSpawnV2);

pub fn require_staged_actor_pair() -> Result<StagedActorPair, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:staged_actor_spawn v2.
    unsafe { require_interface(abi::STAGED_ACTOR_SPAWN, 2) }.map(StagedActorPair)
}

impl StagedActorPair {
    /// Queue both actors and replace the exact held stack in one durable decision.
    /// The first actor must be in the player's current world. Both dimensions
    /// must share the same server save and both destination chunks must be loaded.
    /// An empty survival replacement is accepted only when one damage breaks the stack.
    pub fn compare_spawn_pair(
        self,
        player: Entity<'_>,
        stack: &mut crate::interaction::Stack<'_>,
        kind: ActorKind,
        actors: [(World<'_>, &Spawn<'_>); 2],
        edit: crate::player_transactions::StackEdit<'_>,
    ) -> bool {
        let actors = actors.map(|(world, spawn)| spawn.raw(world, kind));
        // SAFETY: the descriptors, bytes and handles are borrowed until the call returns.
        unsafe {
            (self.0.compare_spawn_pair)(
                &raw const actors,
                player.raw(),
                stack.raw(),
                abi::Str::new(edit.expected),
                abi::Str::new(edit.replacement),
            )
        }
    }
}

pub struct Spawn<'a> {
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub width: f32,
    pub height: f32,
    pub physics: bool,
    pub data: &'a [u8],
}

impl Spawn<'_> {
    fn raw(&self, world: World<'_>, kind: ActorKind) -> abi::NativeEntitySpawn {
        abi::NativeEntitySpawn {
            world: world.raw(),
            kind: kind.0,
            uuid: self.uuid,
            position: abi::Vec3(self.position),
            width: self.width,
            height: self.height,
            physics: self.physics,
            data: abi::Str::new(self.data),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Loaded,
    Tick,
    Used,
    Unloaded,
    Removed,
}

#[derive(Clone, Copy)]
pub struct Actor<'a> {
    pub entity: Entity<'a>,
    pub uuid: [u8; 16],
    raw: abi::EntityRef,
    table: &'static abi::NativeEntitiesV1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Player,
    Skeleton,
}

pub struct SleepingVisual<'a> {
    pub model: Model,
    pub yaw: f32,
    pub offset: [f64; 3],
    pub profile: Option<&'a [u8]>,
    /// Main hand, offhand, feet, legs, chest and head, as saved ItemStack NBT.
    pub equipment: [Option<&'a [u8]>; 6],
}

impl Actor<'_> {
    /// Predict occupied-hand interaction as PASS on the companion client.
    /// Reapply on Loaded. The registered server use callback remains authoritative.
    pub fn enable_empty_hand_prediction(self) -> bool {
        let Some(table) = EMPTY_HAND_PREDICTION.get() else {
            return false;
        };
        // SAFETY: the actor is borrowed through this call.
        unsafe { (table.enable_empty_hand_only)(self.raw) }
    }

    /// Configure whether this actor forwards its own fall to its passengers.
    /// Invoke after configuring its seats, including when restored. This is
    /// not a general immunity for the actor or its riders.
    pub fn set_passenger_fall_damage(self, enable: bool) -> bool {
        passenger_fall_policy().is_ok_and(|table| {
            // SAFETY: the actor is borrowed for the duration of the native call.
            unsafe { (table.set_passenger_fall_damage)(self.entity.raw(), enable) }
        })
    }

    /// Configure one seat per offset and ordered dismount candidates, in local blocks.
    /// Reapply on Loaded; the configuration is runtime state.
    pub fn configure_seats(self, seats: &[[f64; 3]], dismounts: &[[f64; 3]]) -> bool {
        let Some(table) = SEATS.get() else {
            return false;
        };
        // SAFETY: Vec3 is a repr(C) single array field; both slices are borrowed for the call.
        unsafe {
            (table.configure_seats)(
                self.raw,
                seats.as_ptr().cast(),
                seats.len(),
                dismounts.as_ptr().cast(),
                dismounts.len(),
            )
        }
    }

    /// Mount a rider in the specified vacant seat.
    pub fn mount_seat(self, rider: Entity<'_>, seat: usize, force: bool) -> bool {
        let Some(table) = SEATS.get() else {
            return false;
        };
        // SAFETY: both handles are borrowed for this call.
        unsafe { (table.mount_seat)(self.raw, rider.raw(), seat, force) }
    }

    /// Return the assigned seat index for a direct passenger.
    pub fn passenger_seat(self, passenger_id: i32) -> Option<usize> {
        let table = SEATS.get()?;
        // SAFETY: the actor is borrowed for this call.
        usize::try_from(unsafe { (table.passenger_seat)(self.raw, passenger_id) }).ok()
    }

    pub fn switch_seat(self, passenger_id: i32, seat: usize) -> bool {
        let Some(table) = SEATS.get() else {
            return false;
        };
        // SAFETY: the actor is borrowed for this call.
        unsafe { (table.switch_seat)(self.raw, passenger_id, seat) }
    }

    /// Install one policy for each configured seat, or pass an empty slice to clear them.
    pub fn set_seat_policies(self, policies: &[SeatPolicy]) -> bool {
        let Some(table) = RIDING.get() else {
            return false;
        };
        // SAFETY: the actor and the policy array are borrowed for the call.
        unsafe { (table.seat_policies)(self.raw, policies.as_ptr(), policies.len()) }
    }

    /// Set one exact dismount offset per seat, or clear the override with an empty slice.
    pub fn set_seat_dismounts(self, offsets: &[[f64; 3]]) -> bool {
        let Some(table) = SEATS.get() else {
            return false;
        };
        // SAFETY: Vec3 has one repr(C) array field; the slice is borrowed for this call.
        unsafe { (table.seat_dismounts)(self.raw, offsets.as_ptr().cast(), offsets.len()) }
    }

    /// Entity-relative hit in world axes, present during a positioned use callback.
    pub fn clicked_hit(self) -> Option<[f64; 3]> {
        Actors(self.table).clicked_hit(self.entity)
    }

    pub fn data(self) -> Option<Vec<u8>> {
        Actors(self.table).data(self.entity)
    }

    pub fn set_data(self, data: &[u8]) -> bool {
        Actors(self.table).set_data(self.entity, data)
    }

    /// Show an unsaved stock-client model at this actor's current position.
    pub fn show_sleeping(self, visual: &SleepingVisual<'_>) -> bool {
        let Some(table) = VISUALS.get() else {
            return false;
        };
        let request = Self::visual_request(visual);
        // SAFETY: the actor and visual data are borrowed during this call.
        unsafe { (table.show_sleeping)(self.raw, &raw const request) }
    }

    /// Show a horizontal model while retaining the actor's own collision and identity.
    pub fn show_horizontal(self, visual: &SleepingVisual<'_>, face_down: bool) -> bool {
        let Some(table) = HORIZONTAL_VISUAL.get() else {
            return false;
        };
        let request = Self::visual_request(visual);
        // SAFETY: the actor and visual data are borrowed during this call.
        unsafe { (table.show_horizontal)(self.raw, &raw const request, face_down) }
    }

    fn visual_request(visual: &SleepingVisual<'_>) -> abi::NativeEntityVisual {
        abi::NativeEntityVisual {
            model: match visual.model {
                Model::Player => abi::ACTOR_VISUAL_PLAYER,
                Model::Skeleton => abi::ACTOR_VISUAL_SKELETON,
            },
            yaw: visual.yaw,
            offset: abi::Vec3(visual.offset),
            profile: visual.profile.map_or(abi::Str::EMPTY, abi::Str::new),
            equipment: visual
                .equipment
                .map(|item| item.map_or(abi::Str::EMPTY, abi::Str::new)),
        }
    }
}

#[derive(Clone, Copy)]
pub struct TerrainCapture(&'static abi::NativeEntitiesV1TerrainCapture);

impl TerrainCapture {
    /// Settle exact loaded plain block states and the matching durable actor as
    /// one decision. The source must be a live owned mob. Call from the serial
    /// world tick rather than its borrowed entity or interaction callback.
    /// Success owns every captured cell; do not remove or spawn it again.
    pub fn capture(
        self,
        world: World<'_>,
        source: Entity<'_>,
        kind: ActorKind,
        settings: &Spawn<'_>,
        cells: &[abi::NativeTerrainCell],
        require_mob_griefing: bool,
    ) -> bool {
        if !(1..=abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS).contains(&cells.len()) {
            return false;
        }
        let spawn = settings.raw(world, kind);
        // SAFETY: the source, request and slice are all borrowed for this call.
        unsafe {
            (self.0.capture_terrain)(
                source.raw(),
                &raw const spawn,
                cells.as_ptr(),
                cells.len(),
                require_mob_griefing,
            )
        }
    }

    /// Retire the saved captured actor and publish its already-owned block
    /// states' native loot at these loaded landing positions. Pass only the
    /// captured states that pay at landing; fewer than the intake count is
    /// valid, for example a broken root that yields no item.
    pub fn settle_loot(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        uuid: [u8; 16],
        expected: &[u8],
        landings: &[abi::NativeTerrainCell],
    ) -> bool {
        if landings.len() > abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS {
            return false;
        }
        // SAFETY: the handles and bounded descriptors are borrowed only for the call.
        unsafe {
            (self.0.settle_terrain_loot)(
                world.raw(),
                actor.raw(),
                &raw const uuid,
                abi::Str::new(expected),
                landings.as_ptr(),
                landings.len(),
            )
        }
    }
}

pub struct Event<'a> {
    pub actor: Actor<'a>,
    pub world: World<'a>,
    pub player: Option<Player<'a>>,
    pub phase: Phase,
}

fn passenger_fall_policy()
-> Result<&'static abi::NativeEntitiesV1PassengerFall, InterfaceUnavailable> {
    // SAFETY: require_interface checks the complete appended table size.
    unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }
}

pub type OnEvent = fn(Event<'_>) -> bool;
static CALLBACK: OnceLock<OnEvent> = OnceLock::new();
static TABLE: OnceLock<&'static abi::NativeEntitiesV1> = OnceLock::new();
static VISUALS: OnceLock<&'static abi::NativeEntitiesV1Visual> = OnceLock::new();
static HORIZONTAL_VISUAL: OnceLock<&'static abi::NativeEntitiesV1HorizontalVisual> =
    OnceLock::new();
static SEATS: OnceLock<&'static abi::NativeEntitiesV1Seats> = OnceLock::new();
static COMBAT: OnceLock<&'static abi::NativeEntitiesV1Combat> = OnceLock::new();
static DAMAGE_DETAILS: OnceLock<&'static abi::NativeEntitiesV1DamageDetails> = OnceLock::new();
static PERSISTENT_DISMOUNT: OnceLock<&'static abi::NativeEntitiesV1PersistentDismount> =
    OnceLock::new();
static DAMAGE_REGION: OnceLock<&'static abi::NativeEntitiesV1DamageRegion> = OnceLock::new();
static JOURNALED_SPAWN: OnceLock<&'static abi::NativeEntitiesV1JournaledSpawn> = OnceLock::new();
static PLAYER_SPAWN: OnceLock<&'static abi::NativeEntitiesV1PlayerSpawn> = OnceLock::new();
static ITEM_SPAWN: OnceLock<&'static abi::NativeEntitiesV1ItemSpawn> = OnceLock::new();
static RIDING: OnceLock<&'static abi::NativeEntitiesV1Riding> = OnceLock::new();
static PASSENGER_SEATS: OnceLock<&'static abi::NativeEntitiesV1PassengerSeats> = OnceLock::new();
static EMPTY_HAND_PREDICTION: OnceLock<&'static abi::NativeEntitiesV1EmptyHandPrediction> =
    OnceLock::new();
static PASSENGER_SEAT_CALLBACK: OnceLock<PassengerSeats> = OnceLock::new();

/// Read-only native seat admission. Bit zero denotes the first stable seat.
pub type PassengerSeats = fn(World<'_>, Entity<'_>, Entity<'_>) -> u64;

unsafe extern "C" fn passenger_seats(
    world: abi::WorldRef,
    actor: abi::EntityRef,
    rider: abi::EntityRef,
) -> u64 {
    crate::guard("native passenger seats", 0, || {
        let (Some(world), Some(actor), Some(rider), Some(callback)) = (
            World::borrowed(world),
            Entity::borrowed(actor),
            Entity::borrowed(rider),
            PASSENGER_SEAT_CALLBACK.get(),
        ) else {
            return 0;
        };
        callback(world, actor, rider)
    })
}

pub use abi::{SeatPolicy, seat_rider};
static ITEM_SPAWN_CALLBACK: OnceLock<OnItemSpawn> = OnceLock::new();

/// Plan a replacement using the exact saved stack, including its count and components.
/// Return None to keep the drop. The payload must account for the entire stack.
pub type OnItemSpawn = fn(&[u8]) -> Option<Vec<u8>>;
static DAMAGE: OnceLock<OnDamage> = OnceLock::new();

/// The native damage event is delivered synchronously to the actor's owner.
pub struct DamageEvent<'a> {
    pub world: World<'a>,
    pub actor: Entity<'a>,
    pub source: Option<Entity<'a>>,
    pub cause: Option<Entity<'a>>,
    pub position: Option<[f64; 3]>,
    pub amount: f32,
    pub message_id: &'a str,
    /// Available when the source-aware extension was required at startup.
    pub registry_key: Option<&'a str>,
    pub actor_tick: Option<i32>,
    /// Exact index of the published multipart region, if the engine selected one.
    pub region: Option<usize>,
}

pub type OnDamage = fn(DamageEvent<'_>) -> bool;

#[derive(Clone, Copy)]
pub struct Transactions(TransactionTable);

#[derive(Clone, Copy)]
enum TransactionTable {
    V1(&'static abi::ActorTransactionV1),
    V2(&'static abi::ActorTransactionV2),
}

pub struct DataEdit<'a> {
    pub key: &'a str,
    pub expected: Option<&'a [u8]>,
    pub replacement: Option<&'a [u8]>,
}

pub struct PayloadEdit<'a> {
    pub expected: &'a [u8],
    pub replacement: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct ActorPublication(&'static abi::ActorTransactionV3);

#[derive(Clone, Copy)]
pub struct ActorPlayerTransaction(&'static abi::ActorTransactionV3Player);

pub fn require_actor_player_transaction() -> Result<ActorPlayerTransaction, InterfaceUnavailable> {
    // SAFETY: this requires the complete appended v3 table.
    unsafe { require_interface(abi::ACTOR_TRANSACTION, 3) }.map(ActorPlayerTransaction)
}

impl ActorPlayerTransaction {
    /// Replace the exact actor payload and exact physical player slots in one
    /// durable decision. Call outside staged hand or managed menu callbacks.
    #[allow(clippy::too_many_arguments)]
    pub fn compare(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        uuid: [u8; 16],
        player: Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        payload: PayloadEdit<'_>,
    ) -> bool {
        if !(1..=41).contains(&slots.len()) {
            return false;
        }
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(payload.expected),
            replacement: abi::Str::new(payload.replacement),
        };
        let slots: Vec<_> = slots
            .iter()
            .map(|edit| abi::PlayerSlotEdit {
                slot: edit.slot,
                expected: abi::Str::new(edit.expected),
                replacement: abi::Str::new(edit.replacement),
            })
            .collect();
        // SAFETY: the world, actors, slot images and payload are borrowed through the call.
        unsafe {
            (self.0.compare_player)(
                world.raw(),
                actor.raw(),
                &raw const uuid,
                player.raw(),
                slots.as_ptr(),
                slots.len(),
                &raw const payload,
            )
        }
    }
}

pub fn require_actor_publication() -> Result<ActorPublication, InterfaceUnavailable> {
    // SAFETY: this is the published v3 actor transaction table.
    unsafe { require_interface(abi::ACTOR_TRANSACTION, 3) }.map(ActorPublication)
}

impl ActorPublication {
    /// Commit the exact source actor payload, its saved index and all output
    /// actors together. Outputs appear asynchronously; never spawn them again
    /// after a successful call. Every output requires a fresh UUID.
    pub fn compare_publish(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        uuid: [u8; 16],
        payload: PayloadEdit<'_>,
        archive: crate::block_output::ArchiveEdit<'_>,
        outputs: &[(ActorKind, Spawn<'_>)],
    ) -> bool {
        if !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&outputs.len()) {
            return false;
        }
        let payload = abi::ActorPayloadEdit {
            expected: abi::Str::new(payload.expected),
            replacement: abi::Str::new(payload.replacement),
        };
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        let outputs: Vec<_> = outputs
            .iter()
            .map(|(kind, spawn)| spawn.raw(world, *kind))
            .collect();
        // SAFETY: the handles, descriptors and their bytes live through the call.
        unsafe {
            (self.0.compare_publish)(
                world.raw(),
                actor.raw(),
                &raw const uuid,
                &raw const payload,
                &raw const archive,
                outputs.as_ptr(),
                outputs.len(),
            )
        }
    }
}

pub fn require_transactions() -> Result<Transactions, InterfaceUnavailable> {
    // SAFETY: the host publishes the complete named v1 interface.
    unsafe { require_interface(abi::ACTOR_TRANSACTION, 1) }
        .map(|table| Transactions(TransactionTable::V1(table)))
}

/// Require actor transactions with optional custom block-entity coordination.
pub fn require_block_transactions() -> Result<Transactions, InterfaceUnavailable> {
    // SAFETY: the host publishes the complete named v2 interface.
    unsafe { require_interface(abi::ACTOR_TRANSACTION, 2) }
        .map(|table| Transactions(TransactionTable::V2(table)))
}

impl Transactions {
    /// Compare and replace actor payload, named compounds and optional exact
    /// physical player slots in one live operation. No cross-file crash guarantee.
    #[allow(clippy::too_many_arguments)]
    pub fn compare(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        uuid: [u8; 16],
        player: Option<Entity<'_>>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        payload: Option<PayloadEdit<'_>>,
        data: &[DataEdit<'_>],
    ) -> bool {
        self.compare_with_block(world, actor, uuid, player, slots, payload, data, None)
    }

    /// Include a loaded custom block entity guarded by state, incarnation and
    /// complete saved NBT. Requires v2 when a block is supplied. This is live
    /// atomicity only; it does not provide cross-file crash durability.
    #[allow(clippy::too_many_arguments)]
    pub fn compare_with_block(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        uuid: [u8; 16],
        player: Option<Entity<'_>>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
        payload: Option<PayloadEdit<'_>>,
        data: &[DataEdit<'_>],
        block: Option<crate::player_transactions::BlockEntityEdit<'_>>,
    ) -> bool {
        if slots.len() > 37
            || data.len() > 32
            || player.is_some() == slots.is_empty()
            || (payload.is_none() && data.is_empty() && block.is_none())
            || (block.is_some() && matches!(self.0, TransactionTable::V1(_)))
            || data.iter().any(|edit| {
                edit.expected.is_some_and(<[u8]>::is_empty)
                    || edit.replacement.is_some_and(<[u8]>::is_empty)
            })
        {
            return false;
        }
        let slots: Vec<_> = slots
            .iter()
            .map(|edit| abi::PlayerSlotEdit {
                slot: edit.slot,
                expected: abi::Str::new(edit.expected),
                replacement: abi::Str::new(edit.replacement),
            })
            .collect();
        let payload = payload.map(|edit| abi::ActorPayloadEdit {
            expected: abi::Str::new(edit.expected),
            replacement: abi::Str::new(edit.replacement),
        });
        let data: Vec<_> = data
            .iter()
            .map(|edit| abi::ActorDataEdit {
                key: abi::Str::new(edit.key.as_bytes()),
                expected: edit.expected.map_or(abi::Str::EMPTY, abi::Str::new),
                replacement: edit.replacement.map_or(abi::Str::EMPTY, abi::Str::new),
            })
            .collect();
        let block = block.map(|edit| abi::ContentEntityEdit {
            position: edit.position,
            state: edit.expected.state,
            incarnation: edit.expected.incarnation,
            expected: abi::Str::new(&edit.expected.nbt),
            replacement: abi::Str::new(edit.replacement),
        });
        let payload = payload
            .as_ref()
            .map_or(std::ptr::null(), std::ptr::from_ref);
        let player = player.map_or(std::ptr::null(), Entity::raw);
        // SAFETY: handles, descriptors and bytes are borrowed for the call.
        unsafe {
            match self.0 {
                TransactionTable::V1(table) => (table.compare)(
                    world.raw(),
                    actor.raw(),
                    &raw const uuid,
                    player,
                    slots.as_ptr(),
                    slots.len(),
                    payload,
                    data.as_ptr(),
                    data.len(),
                ),
                TransactionTable::V2(table) => (table.compare)(
                    world.raw(),
                    actor.raw(),
                    &raw const uuid,
                    player,
                    slots.as_ptr(),
                    slots.len(),
                    payload,
                    data.as_ptr(),
                    data.len(),
                    block.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                ),
            }
        }
    }
}

pub fn require() -> Result<Actors, InterfaceUnavailable> {
    content::require()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    // SAFETY: this is the registered, versioned native entity table.
    let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
    let _ = TABLE.set(table);
    Ok(Actors(table))
}

impl Actors {
    /// Require the identity-scoped client prediction extension at startup.
    pub fn require_empty_hand_prediction(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: require_interface checks the complete appended table size.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = EMPTY_HAND_PREDICTION.set(table);
        Ok(())
    }

    /// Require the opt-in native vehicle fall policy at startup.
    pub fn require_passenger_fall_policy(self) -> Result<(), InterfaceUnavailable> {
        passenger_fall_policy().map(|_| ())
    }

    /// Register a pure conversion planner after registering the actor kind.
    /// The callback must not mutate the world or debit the original stack.
    pub fn on_item_spawn(
        self,
        registry: &mut Registry<'_>,
        width: f32,
        height: f32,
        physics: bool,
        callback: OnItemSpawn,
    ) -> Result<(), RegistrationError> {
        let table = ITEM_SPAWN
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        ITEM_SPAWN_CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration and callback are valid for this mod.
        RegistrationError::from_code(unsafe {
            (table.on_item_spawn)(registry.reg, width, height, physics, dispatch_item_spawn)
        })
    }

    /// Require reversible admission of loaded plain terrain into a native actor.
    pub fn require_terrain_capture(self) -> Result<TerrainCapture, InterfaceUnavailable> {
        // SAFETY: require_interface validates the appended prefix before returning it.
        unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }.map(TerrainCapture)
    }

    /// Require durable source-to-actor inventory transfer at startup.
    pub fn require_journaled_spawn(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the published extension appends journaled actor spawning.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = JOURNALED_SPAWN.set(table);
        Ok(())
    }

    /// Require the appended spawn operation for exact player slot replacements.
    pub fn require_player_journaled_spawn(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: this is the published extension for guarded player-to-actor publication.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = PLAYER_SPAWN.set(table);
        Ok(())
    }

    /// Compare and replace exact player slots and publish a persistent actor as one transaction.
    /// The mod accounts for the actor's payload and every item removed. Success may precede
    /// the actor's Loaded event. Call from the world tick outside borrowed item-use callbacks.
    pub fn spawn_player_journaled(
        self,
        world: &World<'_>,
        kind: ActorKind,
        settings: &Spawn<'_>,
        player: Entity<'_>,
        slots: &[crate::player_transactions::SlotEdit<'_>],
    ) -> bool {
        let Some(table) = PLAYER_SPAWN.get() else {
            return false;
        };
        if slots.is_empty() || slots.len() > 41 {
            return false;
        }
        let spawn = abi::NativeEntitySpawn {
            world: world.raw(),
            kind: kind.0,
            uuid: settings.uuid,
            position: abi::Vec3(settings.position),
            width: settings.width,
            height: settings.height,
            physics: settings.physics,
            data: abi::Str::new(settings.data),
        };
        let edits: Vec<_> = slots
            .iter()
            .map(|edit| abi::PlayerSlotEdit {
                slot: edit.slot,
                expected: abi::Str::new(edit.expected),
                replacement: abi::Str::new(edit.replacement),
            })
            .collect();
        // SAFETY: the request, actor, player and slot images are borrowed for this call.
        unsafe {
            (table.spawn_player_journaled)(
                &raw const spawn,
                player.raw(),
                edits.as_ptr(),
                edits.len(),
            )
        }
    }

    /// Debit one persistent inventory and publish an actor with the supplied
    /// nonempty payload. The mod accounts for the items in that payload.
    /// On success the actor may appear asynchronously; do not spawn it again
    /// or separately debit the source.
    pub fn spawn_journaled(
        self,
        world: &World<'_>,
        kind: ActorKind,
        settings: &Spawn<'_>,
        source: SpawnSource<'_>,
    ) -> bool {
        let Some(table) = JOURNALED_SPAWN.get() else {
            return false;
        };
        let spawn = settings.raw(*world, kind);
        match source {
            SpawnSource::Player { player, slots } => {
                if slots.is_empty() || slots.len() > 37 {
                    return false;
                }
                let edits: Vec<_> = slots
                    .iter()
                    .map(|edit| abi::PlayerSlotEdit {
                        slot: edit.slot,
                        expected: abi::Str::new(edit.expected),
                        replacement: abi::Str::new(edit.replacement),
                    })
                    .collect();
                // SAFETY: the request, player and slot images are borrowed for the call.
                unsafe {
                    (table.spawn_journaled)(
                        &raw const spawn,
                        player.raw(),
                        edits.as_ptr(),
                        edits.len(),
                        std::ptr::null(),
                        std::ptr::null(),
                    )
                }
            }
            SpawnSource::Archive {
                key,
                expected,
                replacement,
            } => {
                let edit = abi::OutputArchiveEdit {
                    key: key.0,
                    expected_present: true,
                    expected: abi::Str::new(expected),
                    replacement: abi::Str::new(replacement),
                };
                // SAFETY: the request and archive images are borrowed for the call.
                unsafe {
                    (table.spawn_journaled)(
                        &raw const spawn,
                        std::ptr::null(),
                        std::ptr::null(),
                        0,
                        &raw const edit,
                        std::ptr::null(),
                    )
                }
            }
            SpawnSource::Block(edit) => {
                let edit = abi::ContentEntityEdit {
                    position: edit.position,
                    state: edit.expected.state,
                    incarnation: edit.expected.incarnation,
                    expected: abi::Str::new(&edit.expected.nbt),
                    replacement: abi::Str::new(edit.replacement),
                };
                // SAFETY: the request and block images are borrowed for the call.
                unsafe {
                    (table.spawn_journaled)(
                        &raw const spawn,
                        std::ptr::null(),
                        std::ptr::null(),
                        0,
                        std::ptr::null(),
                        &raw const edit,
                    )
                }
            }
        }
    }

    /// Require the appended crash-durable payload/registered archive setter.
    pub fn require_journaled_data(self) -> Result<JournaledData, InterfaceUnavailable> {
        // SAFETY: the host publishes the full appended native entity table.
        unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }.map(JournaledData)
    }

    pub fn require_seats(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the published seats extension starts with the original visual table.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = SEATS.set(table);
        Ok(())
    }

    pub fn require_seat_policies(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the complete published extension size is checked by require_interface.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = RIDING.set(table);
        self.require_seats()
    }

    /// Require durable dismount from a native actor's fixed seat.
    pub fn require_persistent_dismount(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: require_interface checks the complete appended table size.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = PERSISTENT_DISMOUNT.set(table);
        Ok(())
    }

    /// Release one persistent living passenger during the serial world tick.
    /// The actor payload must still match, and both entity chunks must be active.
    pub fn dismount_persistent(
        self,
        world: World<'_>,
        actor: Entity<'_>,
        passenger_id: i32,
        expected_payload: &[u8],
    ) -> bool {
        let Some(table) = PERSISTENT_DISMOUNT.get() else {
            return false;
        };
        // SAFETY: both handles and the payload are borrowed through the call.
        unsafe {
            (table.dismount_persistent)(
                world.raw(),
                actor.raw(),
                passenger_id,
                abi::Str::new(expected_payload),
            )
        }
    }

    pub fn require_passenger_seats(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: require_interface checks the full appended table size.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = PASSENGER_SEATS.set(table);
        Ok(())
    }

    /// Register after the actor kind. The callback may read state when a
    /// rider mounts or changes seats. It must not mutate riding state.
    pub fn on_passenger_seats(
        self,
        registry: &mut Registry<'_>,
        callback: PassengerSeats,
    ) -> Result<(), RegistrationError> {
        let table = PASSENGER_SEATS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        PASSENGER_SEAT_CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration is active and the callback lives with the mod.
        RegistrationError::from_code(unsafe {
            (table.on_passenger_seats)(registry.reg, passenger_seats)
        })
    }

    /// Read the exact click in either an actor event or held-item use callback.
    pub fn clicked_hit(self, actor: Entity<'_>) -> Option<[f64; 3]> {
        let table = SEATS.get()?;
        let mut hit = abi::Vec3::default();
        // SAFETY: the entity and output are borrowed for this call.
        unsafe { (table.clicked_hit)(actor.raw(), &raw mut hit) }.then_some(hit.0)
    }

    /// Query a direct passenger's stable seat from an interaction callback.
    pub fn passenger_seat(self, actor: Entity<'_>, passenger_id: i32) -> Option<usize> {
        let table = SEATS.get()?;
        // SAFETY: the actor is borrowed for this call.
        usize::try_from(unsafe { (table.passenger_seat)(actor.raw(), passenger_id) }).ok()
    }

    /// Switch a direct passenger to a vacant stable seat from an action callback.
    pub fn switch_seat(self, actor: Entity<'_>, passenger_id: i32, seat: usize) -> bool {
        let Some(table) = SEATS.get() else {
            return false;
        };
        // SAFETY: the actor is borrowed for this call.
        unsafe { (table.switch_seat)(actor.raw(), passenger_id, seat) }
    }

    /// Read a native actor's saved payload from a borrowed entity, including in
    /// `Interaction::on_use_actor` callbacks.
    pub fn data(self, actor: Entity<'_>) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: content::bytes,
        };
        // SAFETY: the entity and sink are borrowed for this call.
        unsafe { (self.0.data)(actor.raw(), sink) }.then_some(data)
    }

    /// Replace a native actor's saved payload from a borrowed entity.
    pub fn set_data(self, actor: Entity<'_>, data: &[u8]) -> bool {
        // SAFETY: the entity is borrowed and the host copies the bytes before returning.
        unsafe { (self.0.set_data)(actor.raw(), abi::Str::new(data)) }
    }

    /// Require the stock visual functions added after actor registration first shipped.
    pub fn require_visual(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: this table starts with NativeEntitiesV1 and includes the visual extension.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = VISUALS.set(table);
        Ok(())
    }

    /// Require the companion's horizontal actor visual projection.
    pub fn require_horizontal_visual(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the extension preserves the native entities table prefix.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = HORIZONTAL_VISUAL.set(table);
        self.require_visual()
    }

    /// Require native actor damage and projectile admission.
    pub fn require_combat(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: this is the native entity table with the appended combat extension.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = COMBAT.set(table);
        Ok(())
    }

    /// Require registry identity and native actor tick in damage events.
    pub fn require_damage_details(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the published table appends source-aware registration.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = DAMAGE_DETAILS.set(table);
        let _ = COMBAT.set(&table.base);
        Ok(())
    }

    /// Require source details and the exact struck multipart region.
    pub fn require_damage_region(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the extension preserves the existing native entity table prefix.
        let table: &'static abi::NativeEntitiesV1DamageRegion =
            unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = DAMAGE_REGION.set(table);
        self.require_damage_details()
    }

    /// Register after registering the actor kind. Return true when damage was
    /// applied. The mod owns health, immunity and permanent destruction.
    pub fn on_damage(
        self,
        registry: &mut Registry<'_>,
        callback: OnDamage,
    ) -> Result<(), RegistrationError> {
        let table = COMBAT.get().ok_or(RegistrationError::InvalidDefinition)?;
        DAMAGE
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration and callback are valid for this mod.
        if let Some(region) = DAMAGE_REGION.get() {
            return RegistrationError::from_code(unsafe {
                (region.on_damage_region)(registry.reg, dispatch_damage_region)
            });
        }
        if let Some(details) = DAMAGE_DETAILS.get() {
            return RegistrationError::from_code(unsafe {
                (details.on_damage_details)(registry.reg, dispatch_damage_details)
            });
        }
        RegistrationError::from_code(unsafe { (table.on_damage)(registry.reg, dispatch_damage) })
    }

    pub fn player_profile(self, player: &Player<'_>) -> Option<Vec<u8>> {
        let table = VISUALS.get()?;
        let mut bytes = Vec::new();
        let out = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: content::bytes,
        };
        // SAFETY: the player and output sink are borrowed for the call.
        unsafe { (table.player_profile)(player.raw, out) }.then_some(bytes)
    }

    pub fn register(
        self,
        registry: &mut Registry<'_>,
        callback: OnEvent,
    ) -> Result<ActorKind, RegistrationError> {
        CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        let mut kind = 0;
        // SAFETY: the registry and output live through the call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, dispatch, &raw mut kind)
        })?;
        Ok(ActorKind(kind))
    }

    /// Spawn in a loaded chunk. Use a stable, nonzero UUID for a persistent actor.
    pub fn spawn(self, world: &World<'_>, kind: ActorKind, settings: &Spawn<'_>) -> bool {
        let spawn = abi::NativeEntitySpawn {
            world: world.raw(),
            kind: kind.0,
            uuid: settings.uuid,
            position: abi::Vec3(settings.position),
            width: settings.width,
            height: settings.height,
            physics: settings.physics,
            data: abi::Str::new(settings.data),
        };
        // SAFETY: the world, settings and data are borrowed for the call.
        unsafe { (self.0.spawn)(&raw const spawn) }
    }
}

unsafe extern "C" fn dispatch_item_spawn(stack: abi::Str, sink: abi::Sink) -> bool {
    guard("native actor item spawn", false, || {
        let Some(callback) = ITEM_SPAWN_CALLBACK.get() else {
            return false;
        };
        // SAFETY: the host borrows the complete stack through this callback.
        let Some(payload) = callback(unsafe { stack.bytes() }) else {
            return false;
        };
        if payload.is_empty() || payload.len() > abi::MAX_ENTITY_DATA_BYTES {
            return false;
        }
        // SAFETY: the sink copies the payload synchronously.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&payload)) };
        true
    })
}

unsafe extern "C" fn dispatch(context: *const abi::NativeEntityContext) -> bool {
    guard("native entity event", false, || {
        // SAFETY: the context and its handles are live for this callback.
        let (Some(context), Some(callback), Some(&table)) =
            (unsafe { context.as_ref() }, CALLBACK.get(), TABLE.get())
        else {
            return false;
        };
        let (Some(world), Some(entity)) = (
            World::borrowed(context.world),
            Entity::borrowed(context.entity),
        ) else {
            return false;
        };
        let phase = match context.phase {
            abi::native_entity_phase::LOADED => Phase::Loaded,
            abi::native_entity_phase::TICK => Phase::Tick,
            abi::native_entity_phase::USED => Phase::Used,
            abi::native_entity_phase::UNLOADED => Phase::Unloaded,
            abi::native_entity_phase::REMOVED => Phase::Removed,
            _ => return false,
        };
        callback(Event {
            actor: Actor {
                entity,
                uuid: context.uuid,
                raw: context.entity,
                table,
            },
            world,
            player: Player::new(context.player),
            phase,
        })
    })
}

unsafe extern "C" fn dispatch_damage(context: *const abi::NativeEntityDamage) -> bool {
    guard("native entity damage", false, || {
        // SAFETY: the context and all of its handles are borrowed for the callback.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        dispatch_damage_event(context, None, None, None)
    })
}

unsafe extern "C" fn dispatch_damage_details(
    context: *const abi::NativeEntityDamageDetails,
) -> bool {
    guard("native entity damage details", false, || {
        // SAFETY: host borrows the complete extended context for this callback.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        let Ok(key) = std::str::from_utf8(unsafe { context.registry_key.bytes() }) else {
            return false;
        };
        if key.is_empty() {
            return false;
        }
        dispatch_damage_event(&context.base, Some(key), Some(context.actor_tick), None)
    })
}

unsafe extern "C" fn dispatch_damage_region(context: *const abi::NativeEntityDamageRegion) -> bool {
    guard("native entity damage region", false, || {
        // SAFETY: the complete extended context and registry key are borrowed for the call.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        let Ok(key) = std::str::from_utf8(unsafe { context.base.registry_key.bytes() }) else {
            return false;
        };
        if key.is_empty() {
            return false;
        }
        dispatch_damage_event(
            &context.base.base,
            Some(key),
            Some(context.base.actor_tick),
            usize::try_from(context.region).ok(),
        )
    })
}

fn dispatch_damage_event(
    context: &abi::NativeEntityDamage,
    registry_key: Option<&str>,
    actor_tick: Option<i32>,
    region: Option<usize>,
) -> bool {
    let Some(callback) = DAMAGE.get() else {
        return false;
    };
    let (Some(world), Some(actor), Ok(message_id)) = (
        World::borrowed(context.world),
        Entity::borrowed(context.entity),
        std::str::from_utf8(unsafe { context.message_id.bytes() }),
    ) else {
        return false;
    };
    if !context.amount.is_finite() || context.amount <= 0.0 {
        return false;
    }
    callback(DamageEvent {
        world,
        actor,
        source: Entity::borrowed(context.source),
        cause: Entity::borrowed(context.cause),
        // SAFETY: position is either null or borrowed for this callback.
        position: unsafe { context.position.as_ref() }.map(|position| position.0),
        amount: context.amount,
        message_id,
        registry_key,
        actor_tick,
        region,
    })
}
