//! Capuchin owner commands and equipment.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    interaction::{UseMob, UseResult},
    mob_ai::{self, goal_phase},
    mobs, tags,
};

const STATE: &str = "alexsmobs:capuchin_tricks";
pub const FOLLOW: u64 = 3005;

#[derive(Clone, Copy, Default)]
struct Tricks {
    command: u8,
    dart: bool,
}

impl Tricks {
    fn decode(bytes: &[u8]) -> Self {
        match bytes {
            [command @ 0..=2, dart @ 0..=1] => Self {
                command: *command,
                dart: *dart == 1,
            },
            _ => Self::default(),
        }
    }
    fn load(mob: Entity<'_>) -> Self {
        Self::decode(&mob.data(STATE).unwrap_or_default())
    }
    fn save(self, mob: Entity<'_>) -> bool {
        mob.set_data(STATE, &[self.command, u8::from(self.dart)])
    }
    fn next_command(self) -> u8 {
        (self.command + 1) % 3
    }
}

pub fn sitting(mob: Entity<'_>) -> bool {
    Tricks::load(mob).command == 2
}

pub fn has_dart(mob: Entity<'_>) -> bool {
    Tricks::load(mob).dart
}

pub fn owner_use(click: &mut UseMob<'_>, item: &str) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(tags)) =
        (click.mob, click.player, mobs::require(), tags::require())
    else {
        return UseResult::Pass;
    };
    if super::pack3::owner(mob).is_none_or(|uuid| mobs.uuid(player) != Some(uuid))
        || item == "minecraft:name_tag"
        || [
            "alexsmobs:capuchin_monkey_foodstuffs",
            "alexsmobs:capuchin_monkey_tameables",
            "alexsmobs:capuchin_monkey_breedables",
        ]
        .iter()
        .any(|tag| tags.contains("item", tag, item))
    {
        return UseResult::Pass;
    }
    let mut state = Tricks::load(mob);
    if !state.dart && item == "alexsmobs:ancient_dart" {
        if click.stack.count() == 0 {
            return UseResult::Fail;
        }
        state.dart = true;
        if !state.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
    } else if state.dart && item == "minecraft:shears" {
        if !click.creative {
            let Some(bytes) = click.stack.read() else {
                return UseResult::Fail;
            };
            let Some(damaged) = moddedmc_api::stacks::require()
                .ok()
                .and_then(|stacks| stacks.damage(&bytes, 1))
            else {
                return UseResult::Fail;
            };
            if !click.stack.write(&damaged) {
                return UseResult::Fail;
            }
        }
        state.dart = false;
        if !state.save(mob) {
            return UseResult::Fail;
        }
    } else {
        // Head riding is installed separately; keep sneak clicks available for it.
        if click.sneaking && mobs.passengers(player).is_empty() {
            return UseResult::Pass;
        }
        state.command = state.next_command();
        if !state.save(mob) {
            return UseResult::Fail;
        }
        if state.command == 2
            && let Ok(ai) = mob_ai::require()
        {
            ai.stop(mob);
            ai.set_target(click.world, mob, None);
        }
        mobs.message(
            player,
            ["Capuchin: wander", "Capuchin: follow", "Capuchin: stay"][usize::from(state.command)],
            true,
        );
    }
    UseResult::Success
}

pub fn follow(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(owner), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        super::pack3::owner(mob),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    if Tricks::load(mob).command != 1 || mob.vehicle().is_some() || ai.target(mob).is_some() {
        return false;
    }
    let Some(id) = mobs.by_uuid(world, &owner) else {
        return false;
    };
    entities
        .with_entity(world, id, |player| {
            let Some(target) = player.view() else {
                return false;
            };
            if mobs.uuid(player) != Some(owner) || mobs.game_mode(player) == Some(3) {
                return false;
            }
            let distance: f64 = view
                .position
                .into_iter()
                .zip(target.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum();
            match phase {
                goal_phase::CAN_START => distance >= 100.,
                goal_phase::CONTINUE => distance > 4.,
                goal_phase::TICK => {
                    ai.look_at(mob, target.position);
                    ai.walk_to(mob, target.position, 1.);
                    true
                }
                _ => true,
            }
        })
        .unwrap_or(false)
}

pub fn death(world: World<'_>, mob: Entity<'_>) {
    if !has_dart(mob) {
        return;
    }
    let (Some(view), Ok(stacks)) = (mob.view(), moddedmc_api::stacks::require()) else {
        return;
    };
    let stack = super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("alexsmobs:ancient_dart".into()),
        ),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    if let Ok(bytes) = fastnbt::to_bytes(&stack) {
        stacks.spawn(world, view.position, [0.; 3], &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_cycles_without_losing_equipped_dart() {
        let mut state = Tricks::decode(&[0, 1]);
        for expected in [1, 2, 0] {
            state.command = state.next_command();
            assert_eq!(state.command, expected);
            assert!(state.dart);
        }
        assert_eq!(Tricks::decode(&[3, 1]).command, 0);
        assert!(!Tricks::decode(&[1, 2]).dart);
    }
}
