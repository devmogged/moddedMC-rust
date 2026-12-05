use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    mob_ai,
    mobs::{self, Mob, MobLifecycle, Mobs, carrier_behavior},
};

static LIFE: OnceLock<MobLifecycle> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static TRAVEL: AtomicBool = AtomicBool::new(false);
static MOVING_INPUT: AtomicBool = AtomicBool::new(false);
const KIND: &str = "abi_mob_lifecycle:probe";

fn tick(_: World<'_>, mob: Entity<'_>) {
    let (Some(&life), Some(&mobs)) = (LIFE.get(), MOBS.get()) else {
        return;
    };
    let state = mobs.state(mob).unwrap_or_default();
    let next = match state.first().copied().unwrap_or(0) {
        0 if life
            .attribute_base(mob, "minecraft:movement_speed")
            .is_some_and(|v| (v - 0.45).abs() < 1e-6) =>
        {
            1
        }
        1 if MOVING_INPUT.load(Ordering::Relaxed) => 2,
        2 if life.age(mob).is_some_and(|age| age < 0)
            && life.name(mob).as_deref() == Some("LifecycleProbe") =>
        {
            3
        }
        3 if life.age(mob) == Some(0) => 4,
        _ => return,
    };
    if mobs.set_state(mob, &[next]) {
        if next == 1 && let Ok(ai) = mob_ai::require() {
            ai.walk_to(mob, [1028.5, 105.0, 1025.5], 1.0);
        }
        moddedmc_api::info(&format!("abi_mob_lifecycle tick {next}"));
    }
}

fn travel(_: World<'_>, _: Entity<'_>, input: [f64; 3]) -> Option<[f64; 3]> {
    if !TRAVEL.swap(true, Ordering::Relaxed) {
        moddedmc_api::info("abi_mob_lifecycle travel");
    }
    if (input[0].abs() > 1e-6 || input[2].abs() > 1e-6)
        && !MOVING_INPUT.swap(true, Ordering::Relaxed)
    {
        moddedmc_api::info("abi_mob_lifecycle suppressed moving input");
    }
    Some([0.0; 3])
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        mob_ai::require()?;
        let _ = LIFE.set(mobs::require_lifecycle()?);
        let _ = MOBS.set(mobs::require()?);
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let mobs = MOBS.get().expect("mobs required");
        mobs.add_mob(
            reg,
            &Mob {
                id: KIND,
                carrier: "minecraft:chicken",
                attributes: &[("minecraft:movement_speed", 0.45)],
            },
        )?;
        LIFE.get().expect("lifecycle required").configure(
            reg,
            KIND,
            carrier_behavior::EGG_LAYING | carrier_behavior::FLUTTER,
            Some(tick),
            Some(travel),
        )?;
        mob_ai::require()
            .expect("mob AI required")
            .replace_goals(reg, KIND)?;
        reg.add_command("abi_lifecycle_spawn", "Spawn a lifecycle probe", 0)?;
        moddedmc_api::info("abi_mob_lifecycle ready");
        Ok(())
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let (Some(player), Some(&mobs)) = (command.player, MOBS.get()) else {
            return 0;
        };
        let spawned = player
            .with_entity_context(|world, _| mobs.spawn(world, KIND, [1025.5, 105.0, 1025.5]))
            .flatten()
            .is_some();
        if spawned {
            moddedmc_api::info("abi_mob_lifecycle spawned");
        }
        i32::from(spawned)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_mob_lifecycle");
