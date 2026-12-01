//! Persistent, selectable nonliving entities on the stock interaction carrier.

use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    guard, require_interface,
};

#[derive(Clone, Copy)]
pub struct Actors(&'static abi::NativeEntitiesV1);

#[derive(Clone, Copy)]
pub struct Leashes(&'static abi::ActorLeashesV1);

#[derive(Clone, Copy)]
pub struct Controls(&'static abi::ActorControlsV1);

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
    unsafe { require_interface(abi::ACTOR_LEASHES, 1) }.map(Leashes)
}

impl Leashes {
    /// Live native connection, independent of the mod's saved rope target.
    pub fn holder(self, actor: Entity<'_>) -> Option<LeashHolder> {
        // SAFETY: the actor is borrowed for this call.
        match unsafe { (self.0.holder)(actor.raw()) } {
            abi::LEASH_NONE => Some(LeashHolder::Unbound),
            abi::LEASH_EXPIRED => Some(LeashHolder::Expired),
            id if id > 0 => Some(LeashHolder::Entity(id)),
            _ => None,
        }
    }

    pub fn attach(self, actor: Entity<'_>, expected: LeashHolder, holder: i32) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe { (self.0.attach)(actor.raw(), expected.raw(), holder) }
    }

    pub fn attach_fence(self, actor: Entity<'_>, expected: LeashHolder, pos: abi::Pos) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe { (self.0.attach_fence)(actor.raw(), expected.raw(), pos) }
    }

    pub fn detach(self, actor: Entity<'_>, expected: LeashHolder, drop_lead: bool) -> bool {
        // SAFETY: the actor is borrowed for this call.
        unsafe { (self.0.detach)(actor.raw(), expected.raw(), drop_lead) }
    }
}

#[derive(Clone, Copy)]
pub struct ActorKind(u64);

pub struct Spawn<'a> {
    pub uuid: [u8; 16],
    pub position: [f64; 3],
    pub width: f32,
    pub height: f32,
    pub physics: bool,
    pub data: &'a [u8],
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
        let request = abi::NativeEntityVisual {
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
        };
        // SAFETY: the actor and the borrowed visual settings live for the call.
        unsafe { (table.show_sleeping)(self.raw, &raw const request) }
    }
}

pub struct Event<'a> {
    pub actor: Actor<'a>,
    pub world: World<'a>,
    pub player: Option<Player<'a>>,
    pub phase: Phase,
}

pub type OnEvent = fn(Event<'_>) -> bool;
static CALLBACK: OnceLock<OnEvent> = OnceLock::new();
static TABLE: OnceLock<&'static abi::NativeEntitiesV1> = OnceLock::new();
static VISUALS: OnceLock<&'static abi::NativeEntitiesV1Visual> = OnceLock::new();
static SEATS: OnceLock<&'static abi::NativeEntitiesV1Seats> = OnceLock::new();
static COMBAT: OnceLock<&'static abi::NativeEntitiesV1Combat> = OnceLock::new();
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
}

pub type OnDamage = fn(DamageEvent<'_>) -> bool;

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
    pub fn require_seats(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: the published seats extension starts with the original visual table.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = SEATS.set(table);
        Ok(())
    }

    /// Read the exact click in either an actor event or held-item use callback.
    pub fn clicked_hit(self, actor: Entity<'_>) -> Option<[f64; 3]> {
        let table = SEATS.get()?;
        let mut hit = abi::Vec3::default();
        // SAFETY: the entity and output are borrowed for this call.
        unsafe { (table.clicked_hit)(actor.raw(), &raw mut hit) }.then_some(hit.0)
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

    /// Require native actor damage and projectile admission.
    pub fn require_combat(self) -> Result<(), InterfaceUnavailable> {
        // SAFETY: this is the native entity table with the appended combat extension.
        let table = unsafe { require_interface(abi::NATIVE_ENTITIES, 1) }?;
        let _ = COMBAT.set(table);
        Ok(())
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
        let (Some(context), Some(callback)) = (unsafe { context.as_ref() }, DAMAGE.get()) else {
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
        })
    })
}
