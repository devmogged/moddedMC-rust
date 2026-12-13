//! Pending player death drops. A mod may take the whole batch after storing it.
use std::{ffi::c_void, sync::OnceLock};

use crate::{
    InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::{self, World},
    guard, require_interface,
    saved_data::Key,
};

#[derive(Clone, Copy)]
pub struct PlayerDeaths(&'static abi::PlayerDeathV1);

#[derive(Clone, Copy)]
pub struct PlayerDeathsWithContext(&'static abi::PlayerDeathV1Context);

#[derive(Clone, Copy)]
pub struct PlayerDeathsWithKeptInventory(&'static abi::PlayerDeathWithKeptInventoryV1);

pub struct DeathWithKeptInventory<'a> {
    pub world: World<'a>,
    pub player: Player<'a>,
    pub player_uuid: [u8; 16],
    pub position: [f64; 3],
    pub causing_player: Option<[u8; 16]>,
    pub damage_type: &'a str,
}

pub struct Death<'a> {
    pub world: World<'a>,
    pub player: Player<'a>,
    pub player_uuid: [u8; 16],
    pub position: [f64; 3],
    /// The immediate fatal damage's causing player, including projectile owners.
    /// None for non-player causes (or when using the legacy callback).
    pub causing_player: Option<[u8; 16]>,
    /// Fatal damage registry key; None when using the legacy callback.
    pub damage_type: Option<&'a str>,
    drops: &'a [abi::PlayerDeathStack],
    context: &'a abi::PlayerDeathContext,
}

pub struct Drop<'a> {
    /// Hotbar 0–8, storage 9–35, feet 36, legs 37, chest 38, head 39, offhand 40.
    /// Additional drops have batch-local ordinals starting at 41.
    pub slot: u32,
    /// Vanilla saved item stack, in named-root Java NBT.
    pub stack: &'a [u8],
}

impl Drop<'_> {
    pub fn is_additional(&self) -> bool {
        self.slot >= abi::FIRST_ADDITIONAL_DEATH_SLOT
    }
}

/// A replacement for the provider's saved archive and the items leaving it.
pub struct InventoryPlan {
    pub replacement: Vec<u8>,
    pub drops: Vec<Vec<u8>>,
}

/// An inventory that can supply extra drops to a player's death batch.
pub trait DeathInventory {
    /// Plan against the borrowed archive without mutating live state.
    fn plan(player: [u8; 16], archive: &[u8]) -> Option<InventoryPlan>;

    /// Apply ordinary drop rules if no recipient committed this inventory.
    fn unclaimed(world: World<'_>, player: [u8; 16], position: [f64; 3]);
}

#[derive(Clone, Copy)]
pub struct DeathInventories(&'static abi::DeathInventoriesV1);

pub fn require_inventories() -> Result<DeathInventories, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: the host publishes the complete v1 inventory table.
    unsafe { require_interface(abi::DEATH_INVENTORIES, 1) }.map(DeathInventories)
}

impl DeathInventories {
    pub fn provide<I: DeathInventory>(
        self,
        registry: &mut Registry<'_>,
        key: Key,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar is live and both trampolines are static.
        RegistrationError::from_code(unsafe {
            (self.0.provide)(registry.reg, key.0, plan::<I>, unclaimed::<I>)
        })
    }

    /// A successful claim also commits every contributing inventory edit.
    pub fn on_drops(
        self,
        registry: &mut Registry<'_>,
        claim: Claim,
    ) -> Result<(), RegistrationError> {
        CLAIM
            .set(claim)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the callback borrows the same cause context as the v1 death hook.
        RegistrationError::from_code(unsafe {
            (self.0.on_drops)(registry.reg, dispatch_with_context)
        })
    }
}

unsafe extern "C" fn plan<I: DeathInventory>(
    player: *const [u8; 16],
    archive: abi::Str,
    ctx: *mut c_void,
    emit: abi::DeathInventoryEmit,
) {
    guard("death inventory plan", (), || {
        // SAFETY: the host lends the UUID and archive for this callback.
        let (player, archive) = unsafe { (*player, archive.bytes()) };
        let Some(plan) = I::plan(player, archive) else {
            return;
        };
        let drops: Vec<_> = plan.drops.iter().map(|s| abi::Str::new(s)).collect();
        // SAFETY: the host copies the replacement and stacks before returning.
        unsafe {
            emit(
                ctx,
                abi::Str::new(&plan.replacement),
                drops.as_ptr(),
                drops.len(),
            )
        };
    });
}

unsafe extern "C" fn unclaimed<I: DeathInventory>(
    world: abi::WorldRef,
    player: *const [u8; 16],
    position: abi::Vec3,
) {
    guard("unclaimed death inventory", (), || {
        if let Some(world) = World::borrowed(world) {
            // SAFETY: the host lends the UUID for the callback.
            I::unclaimed(world, unsafe { *player }, position.0);
        }
    });
}

impl<'a> Death<'a> {
    pub fn drops(&self) -> impl ExactSizeIterator<Item = Drop<'a>> {
        self.drops.iter().map(|drop| Drop {
            slot: drop.slot,
            // SAFETY: the ABI borrows the complete batch and every stack for this callback.
            stack: unsafe { drop.stack.bytes() },
        })
    }

    /// Commit the mod's record under a registered saved-data key and claim all the drops.
    /// False leaves the batch available to a later claim or the normal drop path.
    pub fn claim(&mut self, key: Key, record: &[u8]) -> bool {
        if self.drops.is_empty() {
            return false;
        }
        // SAFETY: the transaction and bytes are borrowed for this synchronous call.
        unsafe { (self.context.claim)(self.context.transaction, key.0, abi::Str::new(record)) }
    }
}

/// Inspect or claim the current death batch with `Death::claim`.
pub type Claim = fn(Death<'_>);

static CLAIM: OnceLock<Claim> = OnceLock::new();
static OBSERVE_KEPT_INVENTORY: OnceLock<fn(DeathWithKeptInventory<'_>)> = OnceLock::new();

pub fn require() -> Result<PlayerDeaths, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: PlayerDeathV1 is the published type for the named interface.
    unsafe { require_interface(abi::PLAYER_DEATH, 1) }.map(PlayerDeaths)
}

/// Require the extended table without changing the legacy interface prefix.
pub fn require_context() -> Result<PlayerDeathsWithContext, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: PlayerDeathV1Context is the appended, size-checked table.
    unsafe { require_interface(abi::PLAYER_DEATH, 1) }.map(PlayerDeathsWithContext)
}

/// Observe accepted deaths with retained inventory without claiming drops.
pub fn require_kept_inventory() -> Result<PlayerDeathsWithKeptInventory, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published complete table for the named interface.
    unsafe { require_interface(abi::PLAYER_DEATH_WITH_KEPT_INVENTORY, 1) }
        .map(PlayerDeathsWithKeptInventory)
}

impl PlayerDeathsWithKeptInventory {
    pub fn observe(
        self,
        registry: &mut Registry<'_>,
        observe: fn(DeathWithKeptInventory<'_>),
    ) -> Result<(), RegistrationError> {
        OBSERVE_KEPT_INVENTORY
            .set(observe)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration is live and the trampoline has static lifetime.
        RegistrationError::from_code(unsafe {
            (self.0.observe)(registry.reg, dispatch_kept_inventory)
        })
    }
}

unsafe extern "C" fn dispatch_kept_inventory(
    context: *const abi::PlayerDeathWithKeptInventoryContext,
) {
    guard("player death with kept inventory", (), || {
        // SAFETY: the host lends the context and its fields for this callback.
        let (Some(context), Some(observe)) =
            (unsafe { context.as_ref() }, OBSERVE_KEPT_INVENTORY.get())
        else {
            return;
        };
        let (Some(world), Some(player)) =
            (World::borrowed(context.world), Player::new(context.player))
        else {
            return;
        };
        // SAFETY: the host lends the optional UUID and damage-type bytes for this callback.
        let (causing_player, damage_type) = unsafe {
            (
                context.causing_player_uuid.as_ref().copied(),
                context.damage_type.str(),
            )
        };
        observe(DeathWithKeptInventory {
            world,
            player,
            player_uuid: context.player_uuid,
            position: context.position,
            causing_player,
            damage_type,
        });
    });
}

impl PlayerDeathsWithContext {
    /// Observe unclaimed eligible death batches, including empty batches.
    /// Only a nonempty batch can be claimed. A successful earlier claim
    /// prevents dispatch, exactly as in the legacy interface.
    pub fn on_drops(
        self,
        registry: &mut Registry<'_>,
        claim: Claim,
    ) -> Result<(), RegistrationError> {
        CLAIM
            .set(claim)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the checked table, registration and static trampoline are live.
        RegistrationError::from_code(unsafe {
            (self.0.on_drops_with_context)(registry.reg, dispatch_with_context)
        })
    }
}

impl PlayerDeaths {
    pub fn on_drops(
        self,
        registry: &mut Registry<'_>,
        claim: Claim,
    ) -> Result<(), RegistrationError> {
        CLAIM
            .set(claim)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration handle is live and the callback stays loaded.
        RegistrationError::from_code(unsafe { (self.0.on_drops)(registry.reg, dispatch) })
    }
}

unsafe extern "C" fn dispatch(context: *const abi::PlayerDeathContext) {
    guard("player death drops", (), || {
        // SAFETY: the context is borrowed from the host for this callback.
        let (Some(context), Some(claim)) = (unsafe { context.as_ref() }, CLAIM.get()) else {
            return;
        };
        let (Some(world), Some(player)) =
            (World::borrowed(context.world), Player::new(context.player))
        else {
            return;
        };
        if context.count == 0 || context.drops.is_null() {
            return;
        }
        // SAFETY: the host provides count live entries for the callback duration.
        let drops = unsafe { std::slice::from_raw_parts(context.drops, context.count) };
        claim(Death {
            world,
            player,
            player_uuid: context.player_uuid,
            position: context.position,
            causing_player: None,
            damage_type: None,
            drops,
            context,
        });
    })
}

unsafe extern "C" fn dispatch_with_context(context: *const abi::PlayerDeathContextWithCause) {
    guard("player death context", (), || {
        // SAFETY: the host lends the complete extended context for this callback.
        let (Some(context), Some(claim)) = (unsafe { context.as_ref() }, CLAIM.get()) else {
            return;
        };
        let base = &context.base;
        let (Some(world), Some(player)) = (World::borrowed(base.world), Player::new(base.player))
        else {
            return;
        };
        let drops = if base.count == 0 {
            &[]
        } else if base.drops.is_null() {
            return;
        } else {
            // SAFETY: the host provides count live entries for the callback duration.
            unsafe { std::slice::from_raw_parts(base.drops, base.count) }
        };
        // SAFETY: both the optional UUID and damage key are borrowed for this call.
        let (causing_player, damage_type) = unsafe {
            (
                context.causing_player_uuid.as_ref().copied(),
                context.damage_type.str(),
            )
        };
        claim(Death {
            world,
            player,
            player_uuid: base.player_uuid,
            position: base.position,
            causing_player,
            damage_type: Some(damage_type),
            drops,
            context: base,
        });
    })
}
