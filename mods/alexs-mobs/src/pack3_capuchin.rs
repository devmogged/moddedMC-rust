//! Capuchin owner commands and equipment.
use moddedmc_api::{
    Pos,
    content::{self, World},
    entities::{self, Entity},
    interaction::{UseMob, UseResult},
    mob_ai::{self, goal_phase},
    mobs, tags,
};

const STATE: &str = "alexsmobs:capuchin_tricks";
const RIDE: &str = "alexsmobs:capuchin_ride";
const IDLE_SIT: &str = "alexsmobs:capuchin_idle_sit";
const HEAD_TILT: &str = "alexsmobs:capuchin_head_tilt";
const FOLLOW_NEXT: &str = "alexsmobs:capuchin_follow_next";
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
        mobs::require()
            .ok()
            .and_then(|m| Self::read(m, mob))
            .map_or_else(Self::default, |(_, tricks)| tricks)
    }
    fn read(mobs: mobs::Mobs, mob: Entity<'_>) -> Option<(Vec<u8>, Self)> {
        let before = mobs.state(mob)?;
        let tricks = if before.is_empty() {
            Self::decode(&mob.data(STATE).unwrap_or_default())
        } else {
            match before.as_slice() {
                [0..=2, 0..=1] => Self::decode(&before),
                _ => return None,
            }
        };
        Some((before, tricks))
    }
    fn encode(self) -> [u8; 2] {
        [self.command, u8::from(self.dart)]
    }
    fn save(self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| m.set_state(mob, &self.encode()))
    }
    fn next_command(self) -> u8 {
        (self.command + 1) % 3
    }
}

fn dart_remainder(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut stack: super::MobNbt = fastnbt::from_bytes(bytes).ok()?;
    if !matches!(stack.get("id"), Some(fastnbt::Value::String(id)) if id == "alexsmobs:ancient_dart")
    {
        return None;
    }
    let fastnbt::Value::Int(count) = stack.get_mut("count")? else {
        return None;
    };
    match *count {
        1 => Some(Vec::new()),
        2.. => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

pub fn sitting(mob: Entity<'_>) -> bool {
    Tricks::load(mob).command == 2 || idle_sit_remaining(mob) != 0
}

pub(super) fn eat_sound(world: World<'_>, mob: Entity<'_>) {
    if let (Ok(fx), Some(view)) = (moddedmc_api::effects::require(), mob.view()) {
        let baby = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.age(mob))
            .is_some_and(|age| age < 0);
        let pitch = if baby { 1.5 } else { 1. }
            + (super::random(1000) as f32 - super::random(1000) as f32) * 0.0002;
        fx.emit_game_event(world, "minecraft:eat", view.position, Some(mob.id()));
        fx.play_sound(
            world,
            view.position,
            "minecraft:entity.cat.eat",
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.,
            pitch,
        );
    }
}

pub(super) fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    if immune(damage) {
        return false;
    }
    if super::pack3::owner(mob).is_some()
        && let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require())
        && let Some((source, _)) = ai.damage_source()
        && es.with_entity(world, source, |e| {
            !matches!(
                e.registry_id(),
                "minecraft:player"
                    | "minecraft:arrow"
                    | "minecraft:spectral_arrow"
                    | "minecraft:trident"
            )
        }) == Some(true)
    {
        mob.set_incoming_damage((amount + 1.) / 4.);
    }
    true
}

fn immune(damage: &str) -> bool {
    matches!(damage, "minecraft:fall" | "minecraft:in_wall")
}

fn tilt_active(now: i64, until: i64) -> bool {
    (1..=15).contains(&until.saturating_sub(now))
}

pub(super) fn head_tilt(world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(now) = world.game_time() else {
        return false;
    };
    mob.opaque_data(HEAD_TILT)
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .is_some_and(|bytes| tilt_active(now, i64::from_le_bytes(bytes)))
}

fn start_tilt(world: World<'_>, mob: Entity<'_>) {
    if let Some(now) = world.game_time() {
        mob.set_opaque_data(HEAD_TILT, &now.saturating_add(15).to_le_bytes());
    }
}

pub(super) fn clear_tilt(mob: Entity<'_>) {
    mob.set_opaque_data(HEAD_TILT, &[]);
}

pub(super) fn tempted(world: World<'_>, mob: Entity<'_>) {
    if super::random(14) == 0 {
        start_tilt(world, mob);
    }
}

fn idle_sit_remaining(mob: Entity<'_>) -> u16 {
    mob.opaque_data(IDLE_SIT)
        .and_then(|bytes| <[u8; 2]>::try_from(bytes).ok())
        .map(u16::from_le_bytes)
        .unwrap_or(0)
}

fn next_idle_sit(
    remaining: u16,
    command: u8,
    animated: bool,
    targeted: bool,
    roll: u64,
    duration_roll: u64,
) -> u16 {
    if command != 0 || targeted {
        0
    } else if remaining > 1 {
        remaining - 1
    } else if !animated && roll == 0 {
        301 + duration_roll as u16
    } else {
        0
    }
}

pub fn idle_sit_tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(ai) = mob_ai::require() else { return };
    if mob.age() == Some(1) {
        clear_tilt(mob);
    }
    if mob.step_height() != Some(2.) {
        mob.set_step_height(2.);
    }
    let animated =
        head_tilt(world, mob) || !super::pack3_capuchin_combat::pose(world, mob).is_empty();
    let old = idle_sit_remaining(mob);
    // Java saves the sitting flag but resets its unsaved timer to 75 on load.
    let remaining = if old != 0 && mob.age() == Some(1) {
        76
    } else {
        old
    };
    let next = next_idle_sit(
        remaining,
        Tricks::load(mob).command,
        animated,
        super::pack3_capuchin_combat::dart_target(world, mob).is_some(),
        super::random(1500),
        super::random(250),
    );
    if next != old {
        mob.set_opaque_data(IDLE_SIT, &next.to_le_bytes());
    }
    if next != 0 {
        ai.stop(mob);
    }
    // The idle animation roll follows the idle-sitting decision in Java.
    if !animated && super::random(300) == 0 {
        start_tilt(world, mob);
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
    let Some((before, mut state)) = Tricks::read(mobs, mob) else {
        return UseResult::Fail;
    };
    if !state.dart && item == "alexsmobs:ancient_dart" {
        if click.stack.count() == 0 {
            return UseResult::Fail;
        }
        state.dart = true;
        let committed = if click.creative {
            state.save(mob)
        } else {
            click.stack.read().is_some_and(|held| {
                dart_remainder(&held).is_some_and(|after| {
                    click.compare_hand_entity(&held, &after, &before, &state.encode())
                })
            })
        };
        return if committed {
            UseResult::Consume
        } else {
            UseResult::Fail
        };
    } else if state.dart
        && (item == "minecraft:shears" || tags.contains("item", "c:tools/shear", item))
    {
        state.dart = false;
        let committed = if !click.creative {
            let Some(bytes) = click.stack.read() else {
                return UseResult::Fail;
            };
            let Some(damaged) = moddedmc_api::stacks::require()
                .ok()
                .and_then(|stacks| stacks.damage(&bytes, 1))
            else {
                return UseResult::Fail;
            };
            if damaged == bytes {
                // Unbreaking can leave the tool untouched.
                state.save(mob)
            } else {
                click.compare_hand_entity(&bytes, &damaged, &before, &state.encode())
            }
        } else {
            state.save(mob)
        };
        if !committed {
            return UseResult::Fail;
        }
    } else {
        if click.sneaking && mobs.passengers(player).is_empty() {
            let Some(now) = click.world.game_time() else {
                return UseResult::Fail;
            };
            if !mob.set_opaque_data(RIDE, &now.saturating_add(20).to_le_bytes()) {
                return UseResult::Fail;
            }
            if !mob.start_riding(player.id(), false) {
                mob.set_opaque_data(RIDE, &[]);
                return UseResult::Fail;
            }
            if let Some(body) = player.body() {
                mobs.set_rider_offset(mob, player.id(), [0., body.max[1] - body.min[1] + 0.1, 0.]);
            }
            return UseResult::Success;
        }
        state.command = state.next_command();
        if !state.save(mob) {
            return UseResult::Fail;
        }
        mob.set_opaque_data(IDLE_SIT, &[]);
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
    if mob.age() == Some(1) {
        super::pack3_capuchin_combat::reset_transient(mob);
        mob.set_opaque_data(RIDE, &[]);
    }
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
        .opaque_data(RIDE)
        .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
        .map(i64::from_le_bytes)
        .unwrap_or(now);
    entities.with_entity(world, vehicle, |player| {
        if mobs.uuid(player) != Some(owner) || player.registry_id() != "minecraft:player" {
            return;
        }
        let flags = player.flags();
        if should_dismount(
            now,
            until,
            flags & entities::ENTITY_ALIVE != 0,
            flags & entities::ENTITY_SNEAKING != 0,
        ) {
            if mob.stop_riding() {
                mob.set_opaque_data(RIDE, &[]);
                super::pack3_capuchin_combat::set_ranged_decision(mob, false);
            }
            return;
        }
        super::pack3_capuchin_combat::set_ranged_decision(mob, true);
        if let Some(body) = player.body() {
            mobs.set_rider_offset(mob, player.id(), [0., body.max[1] - body.min[1] + 0.1, 0.]);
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
    follow_owner(
        phase,
        world,
        mob,
        Tricks::load(mob).command == 1 && !sitting(mob),
        100.,
        1.,
    )
}

fn follow_candidate(owner: [f64; 3], offset: [i32; 3]) -> Option<Pos> {
    let p = Pos {
        x: owner[0].floor() as i32 + offset[0],
        y: owner[1].floor() as i32 + offset[1],
        z: owner[2].floor() as i32 + offset[2],
    };
    if (f64::from(p.x) - owner[0]).abs() < 2. && (f64::from(p.z) - owner[2]).abs() < 2. {
        return None;
    }
    Some(p)
}

fn teleport_to_owner(world: World<'_>, mob: Entity<'_>, origin: [f64; 3], owner: [f64; 3]) -> bool {
    let (Some(body), Ok(content), Ok(tags)) = (mob.body(), content::require(), tags::require())
    else {
        return false;
    };
    for _ in 0..10 {
        let Some(p) = follow_candidate(
            owner,
            [
                super::random(7) as i32 - 3,
                super::random(3) as i32 - 1,
                super::random(7) as i32 - 3,
            ],
        ) else {
            continue;
        };
        let below = Pos { y: p.y - 1, ..p };
        let mut states = [0];
        if mob.path_malus(p) != Some(0.)
            || world.block_solid(below) != Some(true)
            || !world.read(&[below], &mut states)
        {
            continue;
        }
        let Some(state) = content.describe_state(states[0]) else {
            continue;
        };
        if tags.contains(
            "block",
            "minecraft:leaves",
            state.split('[').next().unwrap_or(&state),
        ) {
            continue;
        }
        let at = [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5];
        let min = std::array::from_fn(|i| body.min[i] + at[i] - origin[i]);
        let max = std::array::from_fn(|i| body.max[i] + at[i] - origin[i]);
        if mob.collision_box_clear(at, min, max) == Some(true) {
            mob.set_position(at);
            return true;
        }
    }
    false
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
    let capuchin = mobs.kind(mob) == Some("alexsmobs:capuchin_monkey");
    if !enabled || mob.vehicle().is_some() || (!capuchin && ai.target(mob).is_some()) {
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
            if capuchin
                && distance < 900.
                && ai.target(mob).is_some_and(|target| {
                    entities.with_entity(world, target, |e| e.flags() & entities::ENTITY_ALIVE != 0)
                        == Some(true)
                })
            {
                return false;
            }
            match phase {
                goal_phase::CAN_START => distance >= start_distance_squared,
                goal_phase::CONTINUE => distance > 4. && (!capuchin || ai.navigating(mob)),
                goal_phase::START if capuchin => {
                    mob.set_opaque_data(FOLLOW_NEXT, &[]);
                    true
                }
                goal_phase::TICK => {
                    ai.look_at(mob, target.position);
                    if capuchin {
                        let Some(now) = world.game_time() else {
                            return false;
                        };
                        let next = mob
                            .opaque_data(FOLLOW_NEXT)
                            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
                            .map(i64::from_le_bytes)
                            .unwrap_or(now);
                        if now < next {
                            return true;
                        }
                        mob.set_opaque_data(FOLLOW_NEXT, &(now + 10).to_le_bytes());
                        if super::mob_nbt(mob).is_none_or(|nbt| nbt.contains_key("leash")) {
                            return true;
                        }
                        if distance >= 144. {
                            if teleport_to_owner(world, mob, view.position, target.position) {
                                ai.stop(mob);
                            }
                            return true;
                        }
                    }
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
    fn follow_teleport_rejects_near_owner_but_allows_outer_offsets() {
        let owner = [-0.25, 64.5, 8.25];
        assert!(follow_candidate(owner, [1, 1, 1]).is_none());
        let far = follow_candidate(owner, [-3, -1, 0]).unwrap();
        assert_eq!((far.x, far.y, far.z), (-4, 63, 8));
        assert!(follow_candidate(owner, [0, 0, 3]).is_some());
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
    fn dart_debit_retains_stack_components_and_command() {
        use fastnbt::Value;
        let mut stack = super::super::MobNbt::from([
            ("id".into(), Value::String("alexsmobs:ancient_dart".into())),
            ("count".into(), Value::Int(2)),
            ("components".into(), Value::Compound(Default::default())),
        ]);
        let remainder = dart_remainder(&fastnbt::to_bytes(&stack).unwrap()).unwrap();
        stack.insert("count".into(), Value::Int(1));
        let decoded: super::super::MobNbt = fastnbt::from_bytes(&remainder).unwrap();
        assert_eq!(decoded, stack);
        assert!(dart_remainder(&remainder).unwrap().is_empty());
        stack.insert("count".into(), Value::Int(0));
        assert!(dart_remainder(&fastnbt::to_bytes(&stack).unwrap()).is_none());
        assert_eq!(
            Tricks {
                command: 2,
                dart: true
            }
            .encode(),
            [2, 1]
        );
    }

    #[test]
    fn mounting_sneak_grace_lasts_twenty_ticks() {
        assert!(!should_dismount(119, 120, true, true));
        assert!(should_dismount(120, 120, true, true));
        assert!(!should_dismount(130, 120, true, false));
        assert!(should_dismount(100, 120, false, false));
    }

    #[test]
    fn idle_sitting_matches_release_chance_duration_and_interruptions() {
        assert_eq!(next_idle_sit(0, 0, false, false, 0, 0), 301);
        assert_eq!(next_idle_sit(0, 0, false, false, 0, 249), 550);
        assert_eq!(next_idle_sit(0, 0, false, false, 1, 0), 0);
        assert_eq!(next_idle_sit(0, 0, true, false, 0, 0), 0);
        assert_eq!(next_idle_sit(2, 0, false, false, 1, 0), 1);
        assert_eq!(next_idle_sit(1, 0, false, false, 1, 0), 0);
        assert_eq!(next_idle_sit(300, 1, false, false, 0, 0), 0);
        assert_eq!(next_idle_sit(300, 0, false, true, 0, 0), 0);
    }

    #[test]
    fn head_tilt_occupies_fifteen_ticks_and_capuchins_ignore_suffocation() {
        assert!(!tilt_active(99, 115));
        assert!(tilt_active(100, 115));
        assert!(tilt_active(114, 115));
        assert!(!tilt_active(115, 115));
        assert!(immune("minecraft:in_wall"));
        assert!(immune("minecraft:fall"));
        assert!(!immune("minecraft:mob_attack"));
    }
}
