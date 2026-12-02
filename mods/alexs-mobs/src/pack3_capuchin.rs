//! Capuchin owner commands and equipment.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    interaction::{UseMob, UseResult},
    mob_ai::{self, goal_phase},
    mobs, tags,
};

const STATE: &str = "alexsmobs:capuchin_tricks";
const RIDE: &str = "alexsmobs:capuchin_ride";
const IDLE: &str = "alexsmobs:capuchin_idle";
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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Idle {
    sit: u16,
    tilt: u8,
}

impl Idle {
    fn load(mob: Entity<'_>) -> Self {
        match mob.data(IDLE).as_deref() {
            Some([lo, hi, tilt @ 0..=15]) => Self {
                sit: u16::from_le_bytes([*lo, *hi]).min(550),
                tilt: *tilt,
            },
            _ => Self::default(),
        }
    }

    fn save(self, mob: Entity<'_>) -> bool {
        let [lo, hi] = self.sit.to_le_bytes();
        mob.set_data(IDLE, &[lo, hi, self.tilt])
    }

    fn step(
        mut self,
        command: u8,
        target: bool,
        animated: bool,
        sit_roll: u64,
        duration_roll: u64,
        tilt_roll: u64,
    ) -> Self {
        self.sit = self.sit.saturating_sub(1);
        self.tilt = self.tilt.saturating_sub(1);
        if command == 1 || command == 2 || target {
            self.sit = 0;
        } else if self.sit == 0 && !animated && self.tilt == 0 && sit_roll == 0 {
            self.sit = 301 + (duration_roll % 250) as u16;
        }
        if !animated && self.tilt == 0 && tilt_roll == 0 {
            self.tilt = 15;
        }
        self
    }
}

pub fn sitting(mob: Entity<'_>) -> bool {
    Tricks::load(mob).command == 2 || Idle::load(mob).sit > 0
}

pub(super) fn tilting(mob: Entity<'_>) -> bool {
    Idle::load(mob).tilt > 0
}

fn tempted_tilt(distance_squared: f64, roll: u64) -> bool {
    distance_squared < 6.25 && roll == 0
}

pub(super) fn temptation_tick(mob: Entity<'_>, distance_squared: f64) {
    if tempted_tilt(distance_squared, super::random(14)) {
        let mut idle = Idle::load(mob);
        idle.tilt = 15;
        idle.save(mob);
    }
}

pub(super) fn idle_tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(ai) = mob_ai::require() else { return };
    let old = Idle::load(mob);
    let command = Tricks::load(mob).command;
    let next = old.step(
        command,
        ai.target(mob).is_some(),
        !super::pack3_capuchin_combat::pose(world, mob).is_empty(),
        super::random(1500),
        super::random(250),
        super::random(300),
    );
    if next != old {
        next.save(mob);
    }
    if sitting(mob) {
        ai.stop(mob);
    }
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
        if click.sneaking && mobs.passengers(player).is_empty() {
            let Some(now) = click.world.game_time() else {
                return UseResult::Fail;
            };
            if !mob.set_data(RIDE, &now.saturating_add(20).to_le_bytes()) {
                return UseResult::Fail;
            }
            if !mob.start_riding(player.id(), false) {
                mob.set_data(RIDE, &[]);
                return UseResult::Fail;
            }
            return UseResult::Success;
        }
        state.command = state.next_command();
        if !state.save(mob) {
            return UseResult::Fail;
        }
        let mut idle = Idle::load(mob);
        idle.sit = 0;
        idle.save(mob);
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

fn should_dismount(now: i64, until: i64, alive: bool, sneaking: bool) -> bool {
    !alive || (sneaking && now >= until)
}

pub fn ride_tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(vehicle), Some(owner), Some(now), Ok(mobs), Ok(entities)) = (
        mob.vehicle(),
        super::pack3::owner(mob),
        world.game_time(),
        mobs::require(),
        entities::require(),
    ) else {
        return;
    };
    let until = mob
        .data(RIDE)
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .map(i64::from_le_bytes)
        .unwrap_or(now);
    entities.with_entity(world, vehicle, |player| {
        if mobs.uuid(player) != Some(owner) || player.type_id() != "minecraft:player" {
            return;
        }
        let flags = player.flags();
        if should_dismount(
            now,
            until,
            flags & entities::ENTITY_ALIVE != 0,
            flags & entities::ENTITY_SNEAKING != 0,
        ) {
            mob.stop_riding();
            mob.set_data(RIDE, &[]);
            return;
        }
        if let Some(view) = player.view() {
            mob.change(&entities::EntityChange {
                mask: entities::SET_YAW
                    | entities::SET_HEAD_YAW
                    | entities::SET_BODY_YAW
                    | entities::SET_MOTION,
                yaw: view.yaw,
                head_yaw: view.head_yaw,
                body_yaw: view.body_yaw,
                motion: [0.; 3],
                ..Default::default()
            });
        }
    });
}

pub fn follow(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    follow_owner(phase, world, mob, Tricks::load(mob).command == 1, 100., 1.)
}

pub(super) fn follow_owner(
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
    enabled: bool,
    start_distance_squared: f64,
    speed: f64,
) -> bool {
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
    if !enabled || mob.vehicle().is_some() || ai.target(mob).is_some() {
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
                goal_phase::CAN_START => distance >= start_distance_squared,
                goal_phase::CONTINUE => distance > 4.,
                goal_phase::TICK => {
                    ai.look_at(mob, target.position);
                    ai.walk_to(mob, target.position, speed);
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
    fn voluntary_sitting_and_head_tilt_use_source_windows() {
        let state = Idle::default().step(0, false, false, 0, 249, 0);
        assert_eq!(state.sit, 550);
        assert_eq!(state.tilt, 15);
        assert_eq!(state.step(1, false, false, 0, 0, 1).sit, 0);
        assert_eq!(state.step(0, true, false, 0, 0, 1).sit, 0);
        let blocked = Idle::default().step(0, false, true, 0, 0, 0);
        assert_eq!(blocked.sit, 0);
        assert_eq!(blocked.tilt, 0);
    }

    #[test]
    fn temptation_tilt_uses_strict_distance_and_one_in_fourteen_roll() {
        assert!(tempted_tilt(6.24, 0));
        assert!(!tempted_tilt(6.25, 0));
        assert!(!tempted_tilt(0., 13));
    }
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

    #[test]
    fn mounting_sneak_grace_lasts_twenty_ticks() {
        assert!(!should_dismount(119, 120, true, true));
        assert!(should_dismount(120, 120, true, true));
        assert!(!should_dismount(130, 120, true, false));
        assert!(should_dismount(100, 120, false, false));
    }
}
