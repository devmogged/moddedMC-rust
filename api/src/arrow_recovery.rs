//! Native recovery of controlled arrows after a swept terrain impact.
use std::ffi::c_void;

use crate::{InterfaceUnavailable, Pos, abi, content::World, entities::Entity, require_interface};

#[derive(Clone, Copy)]
pub struct ArrowRecovery(&'static abi::ArrowRecoveryV1);

#[derive(Clone, Copy)]
pub struct TypedArrows(&'static abi::ArrowRecoveryV1Typed);

#[derive(Clone, Copy)]
pub struct ArrowDamage(&'static abi::ArrowRecoveryV1Damage);

#[derive(Clone, Copy)]
pub struct ArrowImpact(&'static abi::ArrowRecoveryV1Impact);

pub fn require_impact() -> Result<ArrowImpact, InterfaceUnavailable> {
    // SAFETY: request the complete appended impact interface.
    unsafe { require_interface(abi::ARROW_RECOVERY, 1) }.map(ArrowImpact)
}

impl ArrowImpact {
    /// Apply attributed native arrow damage, rolling back pre-impact fire on rejection.
    pub fn hurt(
        self,
        arrow: Entity<'_>,
        victim: Entity<'_>,
        shooter: Entity<'_>,
        damage: f32,
        fire_ticks: u32,
    ) -> bool {
        // SAFETY: the three entity references are borrowed for the call.
        unsafe { (self.0.hurt_arrow)(victim.raw(), arrow.raw(), shooter.raw(), damage, fire_ticks) }
    }
}

pub fn require_damage() -> Result<ArrowDamage, InterfaceUnavailable> {
    // SAFETY: this is the complete extension after the typed-arrow functions.
    unsafe { require_interface(abi::ARROW_RECOVERY, 1) }.map(ArrowDamage)
}

impl ArrowDamage {
    pub fn modify(self, arrow: Entity<'_>, victim: Entity<'_>, base: f64) -> Option<f64> {
        // SAFETY: both entity references are live for this read-only call.
        let modified = unsafe { (self.0.modify_arrow_damage)(arrow.raw(), victim.raw(), base) };
        modified.is_finite().then_some(modified)
    }
}

pub fn require_typed() -> Result<TypedArrows, InterfaceUnavailable> {
    // SAFETY: request the complete append-only table, including the typed arrow calls.
    unsafe { require_interface(abi::ARROW_RECOVERY, 1) }.map(TypedArrows)
}

impl TypedArrows {
    /// Spawn a controlled arrow with its stack components and firing weapon.
    /// Empty ammunition means a plain arrow. The caller owns sweep and damage.
    pub fn spawn(
        self,
        world: World<'_>,
        shooter: Entity<'_>,
        position: [f64; 3],
        velocity: [f64; 3],
        ammunition: &[u8],
        weapon: &[u8],
    ) -> Option<i32> {
        // SAFETY: the world, shooter and stack bytes are borrowed for this call.
        let id = unsafe {
            (self.0.spawn_typed_arrow)(
                world.raw(),
                shooter.raw(),
                abi::Vec3(position),
                abi::Vec3(velocity),
                abi::Str::new(ammunition),
                abi::Str::new(weapon),
            )
        };
        (id >= 0).then_some(id)
    }

    /// Apply native post-hit effects after an accepted controlled arrow hit.
    pub fn apply_effects(self, arrow: Entity<'_>, victim: Entity<'_>) -> bool {
        // SAFETY: both borrowed entities are live for this call.
        unsafe { (self.0.apply_arrow_effects)(arrow.raw(), victim.raw()) }
    }
}

pub fn require() -> Result<ArrowRecovery, InterfaceUnavailable> {
    // SAFETY: this is the published arrow recovery v1 table.
    unsafe { require_interface(abi::ARROW_RECOVERY, 1) }.map(ArrowRecovery)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecoverableArrowStep {
    Miss,
    Block,
    Entity { id: i32, damage_multiplier: f32 },
    Embedded,
}

impl ArrowRecovery {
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
        let mut contact = abi::ControlledProjectileContact {
            position: abi::Vec3([0.0; 3]),
            target: -1,
            region: -1,
            damage_multiplier: 1.0,
            block: Pos::default(),
            world_border: false,
        };
        // SAFETY: all arguments are borrowed for the synchronous call.
        match unsafe {
            (self.0.step_recoverable_arrow)(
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
}
