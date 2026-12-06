//! Native dispenser actions and TNT priming.
use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    s,
};

#[derive(Clone, Copy)]
pub struct ProjectileWorld(crate::InterfacePrefix<abi::ProjectileWorldV1>);

pub fn require() -> Result<ProjectileWorld, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: the original version-one table ends after spawn_ownerless_controlled.
    unsafe {
        crate::InterfacePrefix::require(
            abi::PROJECTILE_WORLD,
            1,
            std::mem::offset_of!(abi::ProjectileWorldV1, firework_payload),
        )
    }
    .map(ProjectileWorld)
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
            ((&raw const (*self.0.ptr).register_dispense).read())(
                registry.reg,
                s(item),
                callback::<B>,
            )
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
        unsafe {
            ((&raw const (*self.0.ptr).prime_tnt).read())(
                world.raw(),
                position,
                fuse,
                igniter.unwrap_or(-1),
            )
        }
    }

    pub fn require_firework_payload(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ProjectileWorldV1,
                firework_payload
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:projectile_world.firework_payload",
                version: 1,
            })
    }

    /// Apply a firework stack's native area damage and optional attached-entity damage.
    pub fn firework_payload(
        self,
        world: World<'_>,
        source: i32,
        owner: Option<i32>,
        attached: Option<i32>,
        stack: &[u8],
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::ProjectileWorldV1,
            firework_payload
        )) else {
            return false;
        };
        // SAFETY: the field is size checked and the world and stack are borrowed.
        unsafe {
            ((&raw const (*api).firework_payload).read())(
                world.raw(),
                source,
                owner.unwrap_or(-1),
                attached.unwrap_or(-1),
                abi::Str::new(stack),
            )
        }
    }

    pub fn require_clear_piercing(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ProjectileWorldV1, clear_piercing))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:projectile_world.clear_piercing",
                version: 1,
            })
    }

    /// Disable multi-target piercing on a live native arrow or trident.
    pub fn clear_piercing(self, projectile: crate::entities::Entity<'_>) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::ProjectileWorldV1, clear_piercing))
        else {
            return false;
        };
        // SAFETY: the table prefix was checked and the entity is borrowed for the call.
        unsafe { ((&raw const (*api).clear_piercing).read())(projectile.raw()) }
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
            ((&raw const (*self.0.ptr).spawn_ownerless_controlled).read())(
                world.raw(),
                s(kind),
                abi::Vec3(position),
                abi::Vec3(velocity),
            )
        };
        (id >= 0).then_some(id)
    }
}
