//! Optional pre-pickup behavior for add-on blocks tagged `create:wrench_pickup`.
//! Create owns the wrench interaction, block removal and ordinary block loot.
use crate::{InterfaceUnavailable, Pos, abi, content::World, entities::Entity, services};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

pub const NAME: &str = "create:wrench_pickup";
pub const VERSION: u32 = 1;
pub type Callback = unsafe extern "C" fn(abi::WorldRef, abi::EntityRef, Pos, bool) -> bool;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub declare: unsafe extern "C" fn(abi::Str, Callback) -> bool,
}

pub type Prepare = fn(World<'_>, Entity<'_>, Pos, bool) -> bool;
static PREPARE: OnceLock<Prepare> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Wrench(&'static Table);

pub fn require() -> Result<Wrench, InterfaceUnavailable> {
    // SAFETY: this is the immutable table published under NAME v1.
    unsafe { services::require(NAME, VERSION) }.map(Wrench)
}

impl Wrench {
    /// Register during Mod::register. The callback runs synchronously after
    /// permission and loot checks, before Create removes the block. False
    /// vetoes pickup; do not remove the block or award its ordinary block loot.
    /// Require the content and entities APIs before declaring a hook.
    pub fn declare(self, block: &str, prepare: Prepare) -> bool {
        if !std::ptr::fn_addr_eq(*PREPARE.get_or_init(|| prepare), prepare) {
            return false;
        }
        // SAFETY: the name and process-lifetime trampoline are live for registration.
        unsafe { (self.0.declare)(abi::Str::from(block), callback) }
    }
}

/// Call a registered hook from Create's live wrench interaction.
/// # Safety
/// `callback` must implement the v1 contract and accept the live handles.
pub unsafe fn invoke(
    callback: Callback,
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    creative: bool,
) -> bool {
    // SAFETY: the registered callback receives live handles for this call only.
    unsafe { callback(world.raw(), player.raw(), pos, creative) }
}

unsafe extern "C" fn callback(
    raw_world: abi::WorldRef,
    raw_player: abi::EntityRef,
    pos: Pos,
    creative: bool,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let (Some(world), Some(player), Some(prepare)) = (
            World::borrowed(raw_world),
            Entity::borrowed(raw_player),
            PREPARE.get(),
        ) else {
            return false;
        };
        !raw_world.is_null() && prepare(world, player, pos, creative)
    }))
    .unwrap_or(false)
}
