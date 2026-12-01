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
                    uuid,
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
                    uuid,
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
