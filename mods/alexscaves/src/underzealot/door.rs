//! The 2.0.2 Underzealot swings at a closed wooden door on its own ground route.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{World, WorldExtension},
    entities::Entity,
    equipment,
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal},
};

use super::ID;

const OPEN_TICK: i64 = 8;
const SWING_TICKS: i64 = 15;

pub(super) fn supported() -> bool {
    mob_ai::require().is_ok_and(|api| {
        api.require_extension(MobAiExtension::ActiveWoodenDoor)
            .is_ok()
    }) && crate::CONTENT
        .get()
        .is_some_and(|api| api.require_extension(WorldExtension::DoorOpen).is_ok())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<OpenOnRoute>(
            reg,
            &Goal {
                kind: ID,
                key: 0x756e_6465_7264_6f72,
                priority: 2,
                // The release does not own MOVE: the existing navigator continues
                // taking the original route, not an artificial path toward a door.
                controls: 0,
            },
        )
}

#[derive(Default)]
struct OpenOnRoute {
    selected: Option<(Pos, u32)>,
    started: i64,
    cool: i64,
}

impl StatefulGoal for OpenOnRoute {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Ok(ai)) = (world.game_time(), mob_ai::require()) else {
            return false;
        };
        if now < self.cool || mob.vehicle().is_some() || super::ambush::digging(world, mob) {
            return false;
        }
        self.selected = ai
            .active_wooden_door(mob)
            .and_then(|p| Some((p, world.block_state(p)?)));
        self.selected.is_some()
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        let Some(now) = world.game_time() else {
            self.selected = None;
            return;
        };
        self.started = now;
        self.cool = now + SWING_TICKS;
        if let Ok(eq) = equipment::require() {
            eq.swing_living_arm(mob, true);
        }
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.selected.is_some_and(|(pos, state)| {
            mob.vehicle().is_none()
                && !super::ambush::digging(world, mob)
                && world.game_time().is_some_and(|now| now < self.cool)
                && world.block_state(pos) == Some(state)
        })
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some((pos, state)), Some(now), Ok(ai)) =
            (self.selected, world.game_time(), mob_ai::require())
        else {
            return;
        };
        ai.look_at(mob, pos.center());
        if now - self.started == OPEN_TICK && world.block_state(pos) == Some(state) {
            world.set_door_open(pos, true);
            self.selected = None;
        }
    }

    fn stop(&mut self, _: World<'_>, _: Entity<'_>) {
        self.selected = None;
    }
}
