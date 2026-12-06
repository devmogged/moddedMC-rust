//! Native dispenser actions, TNT priming and controlled arrow recovery.
use std::ffi::c_void;

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    entities::Entity,
    s,
};

#[derive(Clone, Copy)]
pub struct ProjectileWorld(InterfacePrefix<abi::ProjectileWorldV1>);

pub fn require() -> Result<ProjectileWorld, InterfaceUnavailable> {
    content::require()?;
    // SAFETY: the size check includes all of the original v1 fields.
    unsafe {
        InterfacePrefix::require(
            abi::PROJECTILE_WORLD,
            1,
            std::mem::offset_of!(abi::ProjectileWorldV1, spawn_ownerless_controlled)
                + size_of::<usize>(),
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecoverableArrowStep {
    Miss,
    Block,
    Entity { id: i32, damage_multiplier: f32 },
    Embedded,
}

impl ProjectileWorld {
    pub fn require_arrow_recovery(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ProjectileWorldV1,
                step_recoverable_arrow
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:projectile_world.step_recoverable_arrow",
                version: 1,
            })
    }

    /// Sweep a recoverable arrow with the ammunition already debited by the caller.
    /// Empty ammunition bytes select a plain arrow. An embedded arrow is now
    /// native and must no longer be moved or discarded by the caller.
    pub fn step_recoverable_arrow<F: Fn(Entity<'_>) -> bool>(
        self,
        projectile: Entity<'_>,
        velocity: [f64; 3],
        ammunition: &[u8],
        filter: F,
    ) -> Option<RecoverableArrowStep> {
        unsafe extern "C" fn accept<F: Fn(Entity<'_>) -> bool>(
            context: *const c_void,
            raw: abi::EntityRef,
        ) -> bool {
            // SAFETY: the host calls synchronously, within the filter's lifetime.
            let filter = unsafe { &*context.cast::<F>() };
            crate::guard("arrow collision filter", false, || {
                Entity::borrowed(raw).is_some_and(filter)
            })
        }
        let api = self.0.upto(std::mem::offset_of!(
            abi::ProjectileWorldV1,
            step_recoverable_arrow
        ))?;
        let mut contact = abi::ControlledProjectileContact {
            position: abi::Vec3([0.0; 3]),
            target: -1,
            region: -1,
            damage_multiplier: 1.0,
            block: Pos::default(),
            world_border: false,
        };
        // SAFETY: the field fits the host's table and all arguments are live for this call.
        match unsafe {
            ((&raw const (*api).step_recoverable_arrow).read())(
                projectile.raw(),
                abi::Vec3(velocity),
                abi::Str::new(ammunition),
                (&raw const filter).cast(),
                accept::<F>,
                &raw mut contact,
            )
        } {
            0 => Some(RecoverableArrowStep::Miss),
            1 => Some(RecoverableArrowStep::Block),
            2 => Some(RecoverableArrowStep::Entity {
                id: contact.target,
                damage_multiplier: contact.damage_multiplier,
            }),
            3 => Some(RecoverableArrowStep::Embedded),
            _ => None,
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_recovery_requires_the_appended_field() {
        let mut prefix = ProjectileWorld(InterfacePrefix {
            ptr: std::ptr::null(),
            size: std::mem::offset_of!(abi::ProjectileWorldV1, step_recoverable_arrow),
        });
        assert!(prefix.require_arrow_recovery().is_err());
        prefix.0.size = size_of::<abi::ProjectileWorldV1>();
        assert!(prefix.require_arrow_recovery().is_ok());
    }
}
