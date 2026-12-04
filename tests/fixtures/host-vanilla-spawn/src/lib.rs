use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    entities::{self, Entity},
    equipment::{self, Slot, SpawnRandom, vanilla_spawn_reason},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
};

static SPAWNS: AtomicUsize = AtomicUsize::new(0);
static GOAL_TICKS: AtomicUsize = AtomicUsize::new(0);

const GOAL: Goal<'static> = Goal {
    kind: "minecraft:zombie",
    key: 1,
    priority: 0,
    controls: goal_control::LOOK,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?;
        let equipment = equipment::require()?;
        equipment.require_vanilla_spawn()?;
        equipment.require_living_hands()?;
        mob_ai::require()?.require_spawn_goal()?;
        mob_ai::require_goal_control()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let ai = mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        ai.on_goal(goal)?;
        equipment.on_vanilla_spawn(reg, "minecraft:zombie", spawned)?;
        reg.add_command("abi_vanilla_spawn", "Verify scoped spawn callbacks", 0)
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let result = check(&command).unwrap_or(false);
        moddedmc_api::info(&format!(
            "abi vanilla spawn count={} ticked={} equipped={result}",
            SPAWNS.load(Relaxed),
            GOAL_TICKS.load(Relaxed) > 0,
        ));
        i32::from(result)
    }
}

fn spawned(_: World<'_>, entity: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    SPAWNS.fetch_add(1, Relaxed);
    let first = random.next_f32();
    let second = random.next_f32();
    let passed = reason == vanilla_spawn_reason::COMMAND
        && entity.type_id().trim_start_matches("minecraft:") == "zombie"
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

fn goal(phase: u32, _: u64, _: World<'_>, _: Entity<'_>) -> bool {
    if phase == goal_phase::TICK {
        GOAL_TICKS.fetch_add(1, Relaxed);
    }
    true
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
