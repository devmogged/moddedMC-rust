//! Native dispenser actions and TNT priming.
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    require_interface, s,
};

#[derive(Clone, Copy)]
pub struct ProjectileWorld(&'static abi::ProjectileWorldV1);

#[derive(Clone, Copy)]
pub struct ProjectileContext(&'static abi::ProjectileWorldV2);

pub fn require_context() -> Result<ProjectileContext, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published version-two table.
    unsafe { require_interface(abi::PROJECTILE_WORLD, 2) }.map(ProjectileContext)
}

impl ProjectileContext {
    /// Spawn a leased arrow from native saved ammunition and weapon stacks.
    /// Empty ammunition selects a plain arrow. The caller still owns the inventory debit.
    pub fn spawn_controlled_arrow(
        self,
        world: World<'_>,
        owner: Option<i32>,
        position: [f64; 3],
        velocity: [f64; 3],
        ammunition: Option<&[u8]>,
        weapon: Option<&[u8]>,
    ) -> Option<i32> {
        // SAFETY: all handles and stack bytes are borrowed for the call.
        let id = unsafe {
            (self.0.spawn_controlled_arrow)(
                world.raw(),
                owner.unwrap_or(-1),
                abi::Vec3(position),
                abi::Vec3(velocity),
                abi::Str::new(ammunition.unwrap_or_default()),
                abi::Str::new(weapon.unwrap_or_default()),
            )
        };
        (id >= 0).then_some(id)
    }
}

pub fn require() -> Result<ProjectileWorld, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::PROJECTILE_WORLD, 1) }.map(ProjectileWorld)
}

/// A registered content item's dispenser action. The stack is an immutable saved stack.
/// Return zero to fail; otherwise return the exact number consumed. Do not access the
/// firing dispenser's inventory from this callback.
pub trait DispenseBehaviour {
    fn dispense(world: World<'_>, position: Pos, facing: u8, stack: &[u8]) -> u8;
}

impl ProjectileWorld {
    /// Register an action for an item already staged by this mod. Facing uses the
    /// vanilla direction IDs: down, up, north, south, west, east (0 through 5).
    pub fn register_dispense<B: DispenseBehaviour>(
        self,
        registry: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn callback<B: DispenseBehaviour>(
            world: abi::WorldRef,
            position: Pos,
            facing: u8,
            stack: abi::Str,
        ) -> u8 {
            let Some(world) = World::borrowed(world) else {
                return 0;
            };
            // SAFETY: the host borrows the saved stack for this synchronous call.
            crate::guard("dispenser action", 0, || {
                B::dispense(world, position, facing, unsafe { stack.bytes() })
            })
        }
        // SAFETY: the registrar and ID are borrowed for the call; callback is static.
        RegistrationError::from_code(unsafe {
            (self.0.register_dispense)(registry.reg, s(item), callback::<B>)
        })
    }

    /// Replace a loaded TNT block with native primed TNT. Fuse is measured in ticks.
    pub fn prime_tnt(
        self,
        world: World<'_>,
        position: Pos,
        fuse: u32,
        igniter: Option<i32>,
    ) -> bool {
        // SAFETY: the world handle is borrowed from the current callback.
        unsafe { (self.0.prime_tnt)(world.raw(), position, fuse, igniter.unwrap_or(-1)) }
    }

    /// Spawn a leased native projectile with no owner, for dispenser-like sources.
    pub fn spawn_ownerless_controlled(
        self,
        world: World<'_>,
        kind: &str,
        position: [f64; 3],
        velocity: [f64; 3],
    ) -> Option<i32> {
        // SAFETY: the world and kind are borrowed for the call.
        let id = unsafe {
            (self.0.spawn_ownerless_controlled)(
                world.raw(),
                s(kind),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        };
        (id >= 0).then_some(id)
    }
}
