//! Observe successful native player block removal, never reversible dig starts.
use std::{ffi::c_void, mem::MaybeUninit, sync::OnceLock};

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World, entities::Entity,
    guard, require_interface,
};

pub use abi::ActorToolMiningView;

#[derive(Clone, Copy)]
pub struct ActorToolMining(&'static abi::ActorToolMiningV1);

pub fn require_actor_tool() -> Result<ActorToolMining, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the version-one actor tool mining table.
    unsafe { require_interface(abi::ACTOR_TOOL_MINING, 1) }.map(ActorToolMining)
}

impl ActorToolMining {
    /// Read the real loaded state, its material cue and the speed of the actor-owned tool.
    pub fn inspect(
        self,
        world: World<'_>,
        owner: Entity<'_>,
        actor: Entity<'_>,
        position: Pos,
        tool: &[u8],
    ) -> Option<ActorToolMiningView> {
        let mut output = MaybeUninit::uninit();
        // SAFETY: the world, actors and tool are borrowed; success initializes output.
        unsafe {
            (self.0.inspect)(
                world.raw(),
                owner.raw(),
                actor.raw(),
                position,
                abi::Str::new(tool),
                output.as_mut_ptr(),
            )
            .then(|| output.assume_init())
        }
    }

    /// Complete a mod-admitted dig, keeping the real player as permission owner.
    /// The caller must establish ability range, timing and custody of its own tool.
    /// A present, empty result means the tool broke; None means nothing was committed.
    pub fn mine(
        self,
        world: World<'_>,
        owner: Entity<'_>,
        position: Pos,
        expected: u32,
        tool: &[u8],
    ) -> Option<Vec<u8>> {
        unsafe extern "C" fn collect(ctx: *mut c_void, _: u64, bytes: abi::Str) {
            // SAFETY: the host borrows the writable output and canonical stack for this call.
            unsafe { &mut *ctx.cast::<Vec<u8>>() }.extend_from_slice(unsafe { bytes.bytes() });
        }
        let mut after = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut after).cast(),
            put: collect,
        };
        // SAFETY: the world, owner, stack and output are borrowed for the action only.
        unsafe {
            (self.0.mine)(
                world.raw(),
                owner.raw(),
                position,
                expected,
                abi::Str::new(tool),
                sink,
            )
        }
        .then_some(after)
    }
}

pub type Observer = fn(World<'_>, Entity<'_>, Pos, u32, &[u8]);
static OBSERVER: OnceLock<Observer> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct PlayerBlockMining(&'static abi::PlayerBlockMiningV1);

pub fn require() -> Result<PlayerBlockMining, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the published player_block_mining v1 table.
    unsafe { require_interface(abi::PLAYER_BLOCK_MINING, 1) }.map(PlayerBlockMining)
}

impl PlayerBlockMining {
    /// Register one observer per mod. The state is the removed state, and the
    /// tool bytes encode the main hand before the break (empty for no tool).
    /// The native cell is committed and mutation locks are no longer held.
    /// This is a notification, not a veto or a loot substitution callback.
    pub fn observe(
        self,
        registry: &mut Registry<'_>,
        observer: Observer,
    ) -> Result<(), RegistrationError> {
        OBSERVER
            .set(observer)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registrar is live and the trampoline remains loaded.
        RegistrationError::from_code(unsafe { (self.0.observe)(registry.reg, dispatch) })
    }
}

unsafe extern "C" fn dispatch(
    raw: abi::WorldRef,
    actor: abi::EntityRef,
    pos: Pos,
    state: u32,
    tool: abi::Str,
) {
    guard("committed player block mining", (), || {
        if let (Some(world), Some(player), Some(observer)) = (
            World::borrowed(raw),
            Entity::borrowed(actor),
            OBSERVER.get(),
        ) {
            // SAFETY: the host lends the canonical tool image to this callback only.
            observer(world, player, pos, state, unsafe { tool.bytes() });
        }
    });
}
