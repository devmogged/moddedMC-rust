//! Goal-local state lives for one selector entry and resets on entity load.

use std::{ffi::c_void, ptr};

use super::{
    Entity, Goal, InterfaceUnavailable, RegistrationError, Registry, World, abi, goal_phase, guard,
    s,
};

/// Each selector owns a separate instance. Store durable gameplay facts on the mob.
/// Like a Java Goal, the default continuation check calls the start predicate.
pub trait StatefulGoal: Default + Send + Sync + 'static {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool;

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn start(&mut self, _world: World<'_>, _mob: Entity<'_>) {}
    fn stop(&mut self, _world: World<'_>, _mob: Entity<'_>) {}
    fn tick(&mut self, _world: World<'_>, _mob: Entity<'_>) {}
}

/// Registration table for goals with state private to the selector.
#[derive(Clone, Copy)]
pub struct StatefulGoals(&'static abi::MobGoalsV3);

pub fn require_stateful_goals() -> Result<StatefulGoals, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: v3 identifies the complete goal factory table.
    unsafe { crate::require_interface(abi::MOB_GOALS, 3) }.map(StatefulGoals)
}

impl StatefulGoals {
    /// Stage a fresh G for each spawn and reload. No global goal handler is required.
    pub fn add<G: StatefulGoal>(
        self,
        reg: &mut Registry<'_>,
        goal: &Goal<'_>,
    ) -> Result<(), RegistrationError> {
        let priority =
            u8::try_from(goal.priority).map_err(|_| RegistrationError::InvalidDefinition)?;
        let factory = abi::GoalFactory {
            create: create::<G>,
            call: call::<G>,
            destroy: destroy::<G>,
        };
        // SAFETY: the registry, species ID and factory are borrowed until add returns.
        RegistrationError::from_code(unsafe {
            (self.0.add)(
                reg.reg,
                s(goal.kind),
                goal.key,
                priority,
                goal.controls,
                &raw const factory,
            )
        })
    }
}

unsafe extern "C" fn create<G: StatefulGoal>() -> *mut c_void {
    guard("goal creation", ptr::null_mut(), || {
        Box::into_raw(Box::<G>::default()).cast()
    })
}

unsafe extern "C" fn call<G: StatefulGoal>(
    instance: *mut c_void,
    phase: u32,
    world: abi::WorldRef,
    mob: abi::EntityRef,
) -> bool {
    guard("stateful goal", false, || {
        let (Some(world), Some(mob)) = (World::borrowed(world), Entity::borrowed(mob)) else {
            return false;
        };
        // SAFETY: the selector lends this factory's live instance exclusively for the phase.
        let goal = unsafe { &mut *instance.cast::<G>() };
        match phase {
            goal_phase::CAN_START => return goal.can_start(world, mob),
            goal_phase::CONTINUE => return goal.should_continue(world, mob),
            goal_phase::START => goal.start(world, mob),
            goal_phase::STOP => goal.stop(world, mob),
            goal_phase::TICK => goal.tick(world, mob),
            _ => return false,
        }
        true
    })
}

unsafe extern "C" fn destroy<G: StatefulGoal>(instance: *mut c_void) {
    guard("goal destruction", (), || {
        // SAFETY: the host returns the Box from create exactly once, after its last call.
        drop(unsafe { Box::from_raw(instance.cast::<G>()) });
    });
}
