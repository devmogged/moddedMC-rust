use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_path::{self, Passage, PathType},
    content::{self, World},
    entities::{self, Entity},
    equipment::{self, Slot, SpawnRandom, vanilla_spawn_reason},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, NativeGoal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnLocation},
};

static SPAWNS: AtomicUsize = AtomicUsize::new(0);
static GOAL_TICKS: AtomicUsize = AtomicUsize::new(0);
static LOGICAL_SPAWNS: AtomicUsize = AtomicUsize::new(0);
const HUNTER: &str = "host-vanilla-spawn-fixture:hunter";
const GRAZER: &str = "host-vanilla-spawn-fixture:grazer";
const PET: &str = "host-vanilla-spawn-fixture:pet";
const PONY: &str = "host-vanilla-spawn-fixture:pony";
const HERD: &str = "host-vanilla-spawn-fixture:herd";
const STRANDED: &str = "host-vanilla-spawn-fixture:stranded";
const SWIMMER: &str = "host-vanilla-spawn-fixture:swimmer";
const FISH: &str = "host-vanilla-spawn-fixture:fish";
const WATER_MOB: &str = "host-vanilla-spawn-fixture:water_mob";
const WALKER: &str = "host-vanilla-spawn-fixture:walker";
const LOGICAL: &str = "host-vanilla-spawn-fixture:mob";

const GOAL: Goal<'static> = Goal {
    kind: "minecraft:zombie",
    key: 1,
    priority: 0,
    controls: goal_control::LOOK,
};

static CYCLES: AtomicUsize = AtomicUsize::new(0);
static RELEASES: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Watch {
    owner: Option<i32>,
    ticks: u8,
    stopped: bool,
    done: bool,
}

impl mob_ai::StatefulGoal for Watch {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        if *self.owner.get_or_insert(mob.id()) != mob.id() {
            moddedmc_api::error("goal owner changed");
            return false;
        }
        !self.done
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        if self.stopped && self.ticks == 2 {
            self.done = true;
            let count = CYCLES.fetch_add(1, Relaxed) + 1;
            moddedmc_api::info(&format!("abi completed goal cycles={count}"));
        }
    }

    fn should_continue(&mut self, _: World<'_>, _: Entity<'_>) -> bool {
        self.ticks < 2
    }

    fn tick(&mut self, _: World<'_>, _: Entity<'_>) {
        self.ticks += 1;
    }

    fn stop(&mut self, _: World<'_>, _: Entity<'_>) {
        self.stopped = true;
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let count = RELEASES.fetch_add(1, Relaxed) + 1;
        moddedmc_api::info(&format!("abi released goal instances={count}"));
    }
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        block_path::require()?;
        content::require()?;
        entities::require()?;
        let equipment = equipment::require()?;
        equipment.require_vanilla_spawn()?;
        equipment.require_living_hands()?;
        mob_ai::require()?.require_extension(mob_ai::MobAiExtension::NavigationGoals)?;
        mob_ai::require_goal_control()?;
        mob_ai::require_goals()?;
        mob_ai::require_aquatic_steering()?;
        mob_ai::require_ground_steering()?;
        mob_ai::require()?.require_extension(mob_ai::MobAiExtension::VanillaTempt)?;
        mob_ai::require_timed_goals()?;
        mob_ai::require_stateful_goals()?;
        mobs::require_push()?;
        mob_ai::require_target_veto()?.require_active_filter()?;
        for ext in [
            MobsExtension::SpawnContext,
            MobsExtension::NaturalSpawns,
            MobsExtension::SuccessfulSpawns,
        ] {
            mobs::require()?.require_extension(ext)?;
        }
        interaction::require()?;
        mobs::require()?.require_native_pet_state()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let ai = mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        ai.on_goal(goal)?;
        equipment.on_vanilla_spawn(reg, "minecraft:zombie", spawned)?;
        let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        mobs.add_mob(
            reg,
            &Mob {
                id: LOGICAL,
                carrier: "minecraft:zombie",
                attributes: &[
                    ("minecraft:max_health", 37.),
                    ("minecraft:movement_speed", 0.375),
                ],
            },
        )?;
        mobs.on_spawn_context(reg, LOGICAL, logical_spawned)?;
        mobs.add_mob(
            reg,
            &Mob {
                id: PET,
                carrier: "minecraft:wolf",
                attributes: &[],
            },
        )?;
        ai.replace_goals(reg, PET)?;
        mobs.add_mob(
            reg,
            &Mob {
                id: PONY,
                carrier: "minecraft:horse",
                attributes: &[],
            },
        )?;
        ai.replace_goals(reg, PONY)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_mob(reg, PONY, order_pony)?;
        let veto =
            mob_ai::require_target_veto().map_err(|_| RegistrationError::InvalidDefinition)?;
        veto.register_active_filter(reg, LOGICAL, can_target)?;
        veto.register_active_filter(reg, PET, can_target)?;
        let goals = mob_ai::require_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
        goals.add(reg, PET, 1, NativeGoal::SitWhenOrderedTo)?;
        goals.add(
            reg,
            PET,
            2,
            NativeGoal::MeleeAttack {
                speed: 1.,
                long_memory: true,
            },
        )?;
        goals.add(
            reg,
            PET,
            3,
            NativeGoal::FollowOwner {
                speed: 1.,
                start: 5.,
                stop: 2.,
            },
        )?;
        goals.add(
            reg,
            PET,
            1,
            NativeGoal::UntamedTarget {
                target: "",
                check_visibility: false,
            },
        )?;
        for (id, carrier) in [
            (HUNTER, "minecraft:wolf"),
            (GRAZER, "minecraft:pig"),
            (HERD, "minecraft:cow"),
            (STRANDED, "minecraft:pig"),
            (SWIMMER, "minecraft:pig"),
            (FISH, "minecraft:cod"),
            (WATER_MOB, "minecraft:cod"),
            (WALKER, "minecraft:phantom"),
        ] {
            mobs.add_mob(
                reg,
                &Mob {
                    id,
                    carrier,
                    attributes: &[],
                },
            )?;
            ai.replace_goals(reg, id)?;
        }
        ai.add_navigation_goal(reg, HERD, native_goal_kind::BABY_ESCAPE_DANGER, 1, 1.25)?;
        goals.add(reg, STRANDED, 1, NativeGoal::TryFindWater)?;
        goals.add(reg, SWIMMER, 1, NativeGoal::TryFindWater)?;
        register_swimmer(reg)?;
        register_walker(reg)?;
        let push = mobs::require_push().map_err(|_| RegistrationError::InvalidDefinition)?;
        push.exclude_pair(reg, HERD, STRANDED)?;
        push.exclude_pair(reg, STRANDED, STRANDED)?;
        if push.exclude_pair(reg, STRANDED, HERD) != Err(RegistrationError::DuplicateId)
            || push.exclude_pair(reg, HERD, "minecraft:pig")
                != Err(RegistrationError::InvalidDefinition)
            || push.exclude_pair(reg, "missing:mob", HERD)
                != Err(RegistrationError::InvalidDefinition)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        ai.add_vanilla_tempt(reg, WALKER, "minecraft:cod", 1, 1.1, false)?;
        veto.register_active_filter(reg, HUNTER, can_target)?;
        let timed =
            mob_ai::require_timed_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (priority, target) in [(0, "minecraft:cow"), (1, "minecraft:pig")] {
            timed.add_target(
                reg,
                HUNTER,
                priority,
                mob_ai::NearestTarget {
                    target,
                    check_interval: 0,
                    check_visibility: true,
                    check_can_navigate: false,
                },
            )?;
        }
        goals.add(
            reg,
            HUNTER,
            2,
            NativeGoal::MeleeAttack {
                speed: 1.,
                long_memory: true,
            },
        )?;
        timed.add_stroll(reg, GRAZER, 2, 1.0, 1)?;
        mob_ai::require_stateful_goals()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add::<Watch>(
                reg,
                &Goal {
                    kind: GRAZER,
                    key: 2,
                    priority: 2,
                    controls: goal_control::LOOK | goal_control::REDUCED_TICK,
                },
            )?;
        mobs.add_spawn(
            reg,
            &Spawn {
                kind: LOGICAL,
                biomes: "minecraft:plains",
                category: SpawnCategory::Monster,
                weight: 120,
                min_count: 1,
                max_count: 2,
                location: SpawnLocation::OnGroundDefaultMob,
                carrier_rules: false,
            },
            |_, spawn| spawn.position.y == -36,
        )?;
        mobs.on_spawned(reg, LOGICAL, group_member)?;
        reg.add_command("abi_vanilla_spawn", "Verify scoped spawn callbacks", 0)?;
        reg.add_command("abi_block_path", "Inspect the pathfinding test cells", 2)?;
        reg.add_command(
            "abi_patrol_spawn",
            "Spawn a native and a logical patrol member",
            1,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag == 2 {
            let passed = check_paths(&command).unwrap_or(false);
            moddedmc_api::info(&format!("abi block path passed={passed}"));
            return i32::from(passed);
        }
        if tag == 1 {
            return i32::from(spawn_patrol(&command).unwrap_or(false));
        }
        let result = check(&command).unwrap_or(false);
        moddedmc_api::info(&format!(
            "abi vanilla spawn count={} ticked={} equipped={result} logical={}",
            SPAWNS.load(Relaxed),
            GOAL_TICKS.load(Relaxed) > 0,
            LOGICAL_SPAWNS.load(Relaxed),
        ));
        i32::from(result)
    }
}

fn register_swimmer(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    use RegistrationError::{DuplicateId, InvalidDefinition};
    let aquatic = mob_ai::require_aquatic_steering().map_err(|_| InvalidDefinition)?;
    for (speed, yaw) in [(0., 3.), (f32::NAN, 3.), (1., 181.)] {
        if aquatic.register(reg, SWIMMER, speed, yaw, false) != Err(InvalidDefinition) {
            return Err(InvalidDefinition);
        }
    }
    aquatic.register(reg, SWIMMER, 1., 3., false)?;
    for kind in [FISH, WATER_MOB] {
        aquatic.register(reg, kind, 1., 3., false)?;
    }
    mobs::require_lifecycle()
        .map_err(|_| InvalidDefinition)?
        .configure(
            reg,
            WATER_MOB,
            mobs::carrier_behavior::WATER_TRAVEL,
            None,
            None,
        )?;
    let other = mob_ai::SmoothSwimming {
        max_turn_x: 85,
        max_turn_y: 10,
        water_speed: 0.75,
        land_speed: 0.5,
        apply_gravity: true,
    };
    let steering = mob_ai::require_steering().map_err(|_| InvalidDefinition)?;
    if steering.smooth_swimming(reg, SWIMMER, other) != Err(DuplicateId) {
        return Err(InvalidDefinition);
    }
    Ok(())
}

fn register_walker(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    use RegistrationError::{DuplicateId, InvalidDefinition};
    let ground = mob_ai::require_ground_steering().map_err(|_| InvalidDefinition)?;
    let aquatic = mob_ai::require_aquatic_steering().map_err(|_| InvalidDefinition)?;
    ground.register(reg, WALKER)?;
    if ground.register(reg, WALKER) != Err(DuplicateId)
        || ground.register(reg, SWIMMER) != Err(DuplicateId)
        || aquatic.register(reg, WALKER, 1., 3., false) != Err(DuplicateId)
        || ground.register(reg, "minecraft:phantom") != Err(InvalidDefinition)
    {
        return Err(InvalidDefinition);
    }
    Ok(())
}

fn order_pony(ctx: &mut UseMob<'_>) -> UseResult {
    let (Ok(mobs), Some(pony), Some(player)) = (mobs::require(), ctx.mob, ctx.player) else {
        return UseResult::Fail;
    };
    let Some(owner) = mobs.uuid(player) else {
        return UseResult::Fail;
    };
    let sit = mobs.pet_owner(pony) != Some(owner);
    if mobs.update_native_pet(pony, owner, sit) && mobs.pet_owner(pony) == Some(owner) {
        moddedmc_api::info(&format!("abi horse pet sitting={sit}"));
        return UseResult::Success;
    }
    UseResult::Fail
}

fn can_target(_: World<'_>, mob: Entity<'_>, candidate: Entity<'_>, _: u32) -> bool {
    !matches!(
        mobs::require().ok().and_then(|m| m.kind(mob)),
        Some(PET | HUNTER)
    ) || candidate.type_id().trim_start_matches("minecraft:") == "pig"
}

fn spawned(_: World<'_>, entity: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    SPAWNS.fetch_add(1, Relaxed);
    let first = random.next_f32();
    let second = random.next_f32();
    let passed = matches!(
        reason,
        vanilla_spawn_reason::COMMAND
            | vanilla_spawn_reason::PATROL
            | vanilla_spawn_reason::NATURAL
    ) && entity.type_id().trim_start_matches("minecraft:") == "zombie"
        && (0.0..1.0).contains(&first)
        && (0.0..1.0).contains(&second)
        && equipment::require().is_ok_and(|equipment| {
            equipment.set_living_equipment(entity, Slot::MainHand, Some(&stack()), false)
        })
        && mob_ai::require_goal_control()
            .is_ok_and(|control| control.add(entity, native_goal_kind::LOOK_AROUND, 7, 0.0, ""))
        && mob_ai::require().is_ok_and(|ai| ai.add_spawn_goal(entity, &GOAL));
    moddedmc_api::info(&format!(
        "abi vanilla spawn reason={reason} passed={passed}"
    ));
}

fn logical_spawned(_: World<'_>, entity: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    LOGICAL_SPAWNS.fetch_add(1, Relaxed);
    let passed = matches!(
        reason,
        vanilla_spawn_reason::PATROL
            | vanilla_spawn_reason::NATURAL
            | vanilla_spawn_reason::COMMAND
    ) && random.below(10).is_some_and(|value| value < 10)
        && mobs::require().ok().and_then(|m| m.kind(entity)) == Some(LOGICAL)
        && mob_ai::require().is_ok_and(|ai| !ai.add_spawn_goal(entity, &GOAL));
    if reason == vanilla_spawn_reason::NATURAL
        && passed
        && let Ok(mobs) = mobs::require()
    {
        let first = mobs.state(entity).is_some_and(|state| state.is_empty());
        mobs.set_state(entity, &[u8::from(first)]);
    }
    moddedmc_api::info(&format!(
        "abi logical spawn reason={reason} passed={passed}"
    ));
}

fn group_member(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    // The per-entity callback must have run exactly once before the group sees this member.
    if let Ok(mobs) = mobs::require()
        && mobs.state(mob).as_deref() == Some(&[1])
    {
        mobs.set_state(mob, &[2]);
    }
    false
}

fn spawn_patrol(command: &Command<'_>) -> Option<bool> {
    use vanilla_spawn_reason as spawn;
    let world = content::require().ok()?.command_world(command)?;
    let mobs = mobs::require().ok()?;
    let pos = [3013.5, 300., 3005.5];
    let rejected = mobs
        .spawn_with_reason(world, LOGICAL, pos, spawn::LOAD)
        .is_none();
    let vanilla = mobs.spawn_with_reason(world, "minecraft:zombie", pos, spawn::PATROL);
    let logical = mobs.spawn_with_reason(world, LOGICAL, [3015.5, 300., 3005.5], spawn::PATROL);
    let passed = rejected && vanilla.is_some() && logical.is_some();
    moddedmc_api::info(&format!("abi patrol spawn passed={passed}"));
    Some(passed)
}

fn goal(phase: u32, _: u64, _: World<'_>, _: Entity<'_>) -> bool {
    if phase == goal_phase::TICK {
        GOAL_TICKS.fetch_add(1, Relaxed);
    }
    true
}

fn check_paths(command: &Command<'_>) -> Option<bool> {
    use moddedmc_api::abi::MobNavigator::{
        Amphibious, AmphibiousSwimmer, BreachingSwimmer, Swimming,
    };

    let world = content::require().ok()?.command_world(command)?;
    let paths = block_path::require().ok()?;
    let read = |x, mode| paths.inspect(world, Pos { x, y: 180, z: 1030 }, mode);
    for (x, mode, pathfindable, water) in [
        (1025, PathType::Land, true, false),
        (1025, PathType::Air, true, false),
        (1025, PathType::Water, false, false),
        (1026, PathType::Land, false, false),
        (1027, PathType::Water, true, true),
        (1029, PathType::Water, false, true),
        (1031, PathType::Water, true, true),
        (1031, PathType::Air, false, true),
    ] {
        let observed = read(x, mode)?;
        if observed
            != (Passage {
                pathfindable,
                water,
            })
        {
            moddedmc_api::error(&format!("unexpected path at x={x}: {observed:?}"));
            return Some(false);
        }
    }
    if read(1_000_000, PathType::Water).is_some() {
        return Some(false);
    }
    let ai = mob_ai::require().ok()?;
    // A zero-radius sample has exactly one candidate. The amphibious swimmer
    // accepts water underneath, but rejects unsupported air above the pool.
    for (y, submerged) in [(180., true), (187., false)] {
        let id = mobs::require()
            .ok()?
            .spawn(world, SWIMMER, [1035.5, y, 1035.5])?;
        if !entities::require().ok()?.with_entity(world, id, |mob| {
            [
                (Swimming, true),
                (BreachingSwimmer, true),
                (Amphibious, false),
                (AmphibiousSwimmer, submerged),
            ]
            .into_iter()
            .all(|(mode, expected)| {
                ai.set_navigator(mob, mode)
                    && ai.random_ground_position(mob, 0, 0, false).is_some() == expected
            })
        })? {
            return Some(false);
        }
    }
    Some(true)
}

fn check(command: &Command<'_>) -> Option<bool> {
    let world = content::require().ok()?.command_world(command)?;
    let entities = entities::require().ok()?;
    let equipment = equipment::require().ok()?;
    let ai = mob_ai::require().ok()?;
    let native = mob_ai::require_goal_control().ok()?;
    let mut equipped = false;
    let mut pig = false;
    for id in entities.entities_in(world, [3000., 299., 3000.], [3010., 307., 3010.], 0) {
        entities.with_entity(world, id, |entity| {
            match entity.type_id().trim_start_matches("minecraft:") {
                "zombie" => {
                    equipped = equipment.living_held_item(entity, true).as_deref()
                        == Some("minecraft:iron_sword")
                        && !ai.add_spawn_goal(entity, &GOAL)
                        && !native.add(entity, native_goal_kind::LOOK_AROUND, 7, 0.0, "");
                }
                "pig" => pig = equipment.living_held_item(entity, true).is_none(),
                _ => {}
            }
        });
    }
    Some(equipped && pig)
}

fn stack() -> Vec<u8> {
    let id = "minecraft:iron_sword";
    let mut bytes = vec![10, 0, 0, 8, 0, 2, b'i', b'd'];
    bytes.extend((id.len() as u16).to_be_bytes());
    bytes.extend(id.bytes());
    bytes.extend([3, 0, 5, b'c', b'o', b'u', b'n', b't']);
    bytes.extend(1i32.to_be_bytes());
    bytes.push(0);
    bytes
}

moddedmc_api::export_mod!(Fixture);
