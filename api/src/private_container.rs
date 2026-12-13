//! Private loot sources attached to real native chest carts and item frames.
use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
    entities::Entity,
};
use std::{ffi::c_void, sync::OnceLock};

#[derive(Clone, Copy)]
pub struct PrivateContainers(InterfacePrefix<abi::PrivateContainersV1Markers>);

/// Native frames owned by a registered private container provider.
#[derive(Clone, Copy)]
pub struct PrivateItemFrames(&'static abi::PrivateItemFramesV1);

pub fn require_item_frames() -> Result<PrivateItemFrames, InterfaceUnavailable> {
    // SAFETY: the host publishes the complete v1 frame creation table.
    unsafe { crate::require_interface(abi::PRIVATE_ITEM_FRAMES, 1) }.map(PrivateItemFrames)
}

impl PrivateItemFrames {
    /// Place a frame inside a loaded cell. The saved stack must contain exactly one item.
    pub fn spawn(self, world: World<'_>, pos: Pos, face: u8, owner: &str, stack: &[u8]) -> bool {
        // SAFETY: the world, provider name and stack are borrowed for this call.
        unsafe {
            (self.0.spawn)(
                world.raw(),
                pos,
                face,
                abi::Str::from(owner),
                abi::Str::new(stack),
            )
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Cart,
    Frame,
}

impl Family {
    fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            abi::PRIVATE_CART => Some(Self::Cart),
            abi::PRIVATE_FRAME => Some(Self::Frame),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Propose,
    Use,
    Damage,
    View,
    Tick,
    Break,
    EndShip,
    SelfSupport,
}

#[derive(Clone, Copy)]
pub enum CartSettlement {
    Keep = 0,
    Remove = 1,
    Replace = 2,
    Destroy = 3,
}

pub struct Event<'a> {
    pub world: World<'a>,
    pub entity: Entity<'a>,
    pub player: Option<Entity<'a>>,
    pub uuid: [u8; 16],
    pub entity_id: i32,
    pub family: Family,
    pub phase: Phase,
    pub structure: bool,
    pub held_item: bool,
    pub sneaking: bool,
    pub nbt: &'a [u8],
    pub damage_type: &'a str,
}

type Callback = fn(Event<'_>) -> bool;
static CALLBACK: OnceLock<Callback> = OnceLock::new();

pub fn require() -> Result<PrivateContainers, InterfaceUnavailable> {
    // SAFETY: the published prefix ends with claim_drops.
    unsafe {
        InterfacePrefix::require(
            abi::PRIVATE_CONTAINERS,
            1,
            std::mem::offset_of!(abi::PrivateContainersV1, claim_drops),
        )
    }
    .map(PrivateContainers)
}

impl PrivateContainers {
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        callback: Callback,
    ) -> Result<(), RegistrationError> {
        CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration and the callback are live for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).base.base.base.register).read())(registry.reg, dispatch)
        })
    }

    /// Spawn a native chest cart whose table is owned by a registered provider.
    pub fn spawn_cart(
        self,
        world: World<'_>,
        pos: Pos,
        yaw: f32,
        owner: &str,
        table: &str,
        seed: i64,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::PrivateContainersV1Lifecycle,
            base
        )) else {
            return false;
        };
        if self
            .0
            .upto(std::mem::offset_of!(
                abi::PrivateContainersV1Spawn,
                spawn_cart
            ))
            .is_none()
        {
            return false;
        }
        // SAFETY: checked field, borrowed world and identifiers.
        unsafe {
            ((&raw const (*api).base.base.spawn_cart).read())(
                world.raw(),
                pos,
                yaw,
                abi::Str::from(owner),
                abi::Str::from(table),
                seed,
            )
        }
    }

    /// Settle one exact native cart, its private archive and its drops.
    pub fn settle_cart(
        self,
        entity: Entity<'_>,
        owner: &str,
        expected: &[u8],
        mode: CartSettlement,
        stacks: &[&[u8]],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::PrivateContainersV1Lifecycle,
            settle_cart
        )) else {
            return false;
        };
        if expected.is_empty() || stacks.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        let stacks: Vec<_> = stacks.iter().map(|bytes| abi::Str::new(bytes)).collect();
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the table is size checked, and descriptors are borrowed until return.
        unsafe {
            ((&raw const (*api).base.settle_cart).read())(
                entity.raw(),
                abi::Str::from(owner),
                abi::Str::new(expected),
                mode as u32,
                stacks.as_ptr(),
                stacks.len(),
                &raw const archive,
            )
        }
    }

    /// Select an End-ship chest table or request a distinct proposal for its generated frame.
    pub fn end_ship_elytra(
        self,
        registry: &mut Registry<'_>,
        chest_table: Option<&str>,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::PrivateContainersV1Markers,
                end_ship_elytra
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: checked extension and synchronous borrowed registration.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).end_ship_elytra).read())(
                registry.reg,
                abi::Str::from(chest_table.unwrap_or("")),
            )
        })
    }

    pub fn inspect(self, entity: Entity<'_>, owner: &str) -> Option<(Family, Vec<u8>)> {
        let mut output: Option<(Family, Vec<u8>)> = None;
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: collect,
        };
        // SAFETY: the handle, owner and output slot are borrowed synchronously.
        unsafe {
            ((&raw const (*self.0.ptr).base.base.base.inspect).read())(
                entity.raw(),
                abi::Str::from(owner),
                sink,
            )
        }
        .then_some(())?;
        output
    }

    /// Commit the exact archive preimage and drop outputs while the native
    /// frame and its reserved source are fenced. Never spawn the outputs
    /// separately. The source remains intact for other players.
    pub fn claim_drops(
        self,
        entity: Entity<'_>,
        owner: &str,
        expected: &[u8],
        stacks: &[&[u8]],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if expected.is_empty() || stacks.len() > abi::MAX_BLOCK_BREAK_DROPS {
            return false;
        }
        let stacks: Vec<_> = stacks.iter().map(|bytes| abi::Str::new(bytes)).collect();
        let archive = abi::OutputArchiveEdit {
            key: archive.key.0,
            expected_present: archive.expected.is_some(),
            expected: abi::Str::new(archive.expected.unwrap_or_default()),
            replacement: abi::Str::new(archive.replacement),
        };
        // SAFETY: the entity and all descriptors are borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).base.base.base.claim_drops).read())(
                entity.raw(),
                abi::Str::from(owner),
                abi::Str::new(expected),
                stacks.as_ptr(),
                stacks.len(),
                &raw const archive,
            )
        }
    }
}

unsafe extern "C" fn collect(ctx: *mut c_void, key: u64, value: abi::Str) {
    // SAFETY: inspect supplies a live output slot and borrowed bytes.
    let output = unsafe { &mut *ctx.cast::<Option<(Family, Vec<u8>)>>() };
    if (1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&value.len) {
        *output = u32::try_from(key)
            .ok()
            .and_then(Family::from_raw)
            .map(|family| (family, unsafe { value.bytes() }.to_vec()));
    }
}

unsafe extern "C" fn dispatch(raw: *const abi::PrivateContainerEvent) -> bool {
    crate::guard("private container", false, || {
        let Some(raw) = (unsafe { raw.as_ref() }) else {
            return false;
        };
        let (Some(world), Some(entity), Some(family), Some(callback)) = (
            World::borrowed(raw.world),
            Entity::borrowed(raw.entity),
            Family::from_raw(raw.family),
            CALLBACK.get(),
        ) else {
            return false;
        };
        let phase = match raw.phase {
            abi::PRIVATE_PROPOSE => Phase::Propose,
            abi::PRIVATE_USE => Phase::Use,
            abi::PRIVATE_DAMAGE => Phase::Damage,
            abi::PRIVATE_VIEW => Phase::View,
            abi::PRIVATE_TICK => Phase::Tick,
            abi::PRIVATE_BREAK => Phase::Break,
            abi::PRIVATE_END_SHIP => Phase::EndShip,
            abi::PRIVATE_SELF_SUPPORT => Phase::SelfSupport,
            _ => return false,
        };
        if !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&raw.nbt.len) {
            return false;
        }
        // SAFETY: the host borrows the source and damage key through the callback.
        callback(Event {
            world,
            entity,
            player: Entity::borrowed(raw.player),
            uuid: raw.uuid,
            entity_id: raw.entity_id,
            family,
            phase,
            structure: raw.structure,
            held_item: raw.held_item,
            sneaking: raw.sneaking,
            nbt: unsafe { raw.nbt.bytes() },
            damage_type: unsafe { raw.damage_type.str() },
        })
    })
}
