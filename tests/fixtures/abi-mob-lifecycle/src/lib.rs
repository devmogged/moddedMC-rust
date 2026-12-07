use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, goal_control, goal_phase},
    mobs::{self, Mob, MobLifecycle, MobMoveTarget, Mobs, carrier_behavior},
};

static LIFE: OnceLock<MobLifecycle> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static TRAVEL: AtomicBool = AtomicBool::new(false);
static MOVING_INPUT: AtomicBool = AtomicBool::new(false);
const KIND: &str = "abi_mob_lifecycle:probe";
const FLIGHT: &str = "abi_mob_lifecycle:flight";
const SWIM: &str = "abi_mob_lifecycle:swim";
const START: [f64; 3] = [1025.5, 107.0, 1025.5];
const END: [f64; 3] = [1033.5, 111.0, 1025.5];
const BLOCKED: [f64; 3] = [1036.5, 111.0, 1025.5];
const SWIM_START: [f64; 3] = [1025.5, 106.0, 1025.5];
const SWIM_END: [f64; 3] = [1033.5, 108.0, 1025.5];

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

fn flight_tick(mob: Entity<'_>, mobs: Mobs) {
    let (Ok(ai), Some(view)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    let state = mobs.state(mob).unwrap_or_default();
    let phase = state.first().copied().unwrap_or(0);
    match phase {
        0 => {
            mobs.set_no_gravity(mob, true);
            let reaches = ai.navigation_reaches(mob, END, 0.5);
            moddedmc_api::info(&format!(
                "abi_flight request at {:?}, reaches={reaches:?}",
                view.position
            ));
            if reaches == Some(true) && ai.walk_to(mob, END, 1.25) {
                mobs.set_state(mob, &[1]);
            }
        }
        1 if state.get(1) != Some(&1)
            && (1028.8..=1030.2).contains(&view.position[0])
            && view.position[1] >= 109.99
            && (1024.0..1039.0).contains(&view.position[2]) =>
        {
            moddedmc_api::info("abi_flight crossed above the wall");
            mobs.set_state(mob, &[1, 1]);
        }
        // Native requests use a one-block target reach range; the final node
        // may therefore be adjacent to the requested block.
        1 if state.get(1) == Some(&1)
            && !ai.navigating(mob)
            && distance(view.position, END) < 2.0 =>
        {
            moddedmc_api::info("abi_flight reached elevated destination");
            ai.walk_to(mob, START, 1.25);
            ai.stop(mob);
            if !ai.navigating(mob) && ai.navigation_waypoint(mob).is_none() {
                moddedmc_api::info("abi_flight pending route cancelled");
                mobs.set_state(mob, &[2]);
            }
        }
        6 if ai.navigation_reaches(mob, BLOCKED, 0.25) == Some(false) => {
            moddedmc_api::info("abi_flight enclosed destination unreachable");
            if ai.walk_to(mob, BLOCKED, 1.25) {
                mobs.set_state(mob, &[7]);
            }
        }
        7 if !ai.navigating(mob)
            && ai.navigation_waypoint(mob).is_none()
            && distance(view.position, BLOCKED) >= 1.0 =>
        {
            moddedmc_api::info("abi_flight blocked route ended outside destination");
            mobs.set_state(mob, &[8]);
        }
        8 if mob.age() == Some(1) => {
            if ai.navigation_waypoint(mob).is_none()
                && ai.navigation_reaches(mob, START, 0.5) == Some(true)
                && ai.walk_to(mob, START, 1.25)
            {
                moddedmc_api::info("abi_flight restored evaluator after reload");
                mobs.set_state(mob, &[9]);
            }
        }
        9 if !ai.navigating(mob) && distance(view.position, START) < 2.0 => {
            ai.stop(mob);
            mobs.set_state(mob, &[10]);
            moddedmc_api::info("abi_flight returned after reload");
        }
        1 if mob.age().is_some_and(|age| age % 40 == 0) => {
            moddedmc_api::info(&format!(
                "abi_flight progress {:?}, waypoint={:?}, navigating={}",
                view.position,
                ai.navigation_waypoint(mob),
                ai.navigating(mob)
            ));
        }
        _ => {}
    }
}

// Exercise cancellation through the real goal selector's STOP callback,
// after a reverse path has actually become actionable.
fn flight_goal(phase: u32, _: u64, _: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(&mobs), Ok(ai)) = (MOBS.get(), mob_ai::require()) else {
        return false;
    };
    let state = mobs.state(mob).and_then(|s| s.first().copied());
    match phase {
        goal_phase::CAN_START => state == Some(3),
        goal_phase::START => ai.walk_to(mob, START, 1.25) && mobs.set_state(mob, &[4]),
        goal_phase::CONTINUE => state == Some(4) && ai.navigation_waypoint(mob).is_none(),
        goal_phase::STOP => {
            if state != Some(4) || ai.navigation_waypoint(mob).is_none() {
                return false;
            }
            ai.stop(mob);
            if !ai.navigating(mob) && ai.navigation_waypoint(mob).is_none() {
                moddedmc_api::info("abi_flight active route cancelled by goal stop");
                return mobs.set_state(mob, &[5]);
            }
            false
        }
        _ => true,
    }
}

fn flight_control(_: World<'_>, mob: Entity<'_>, target: Option<MobMoveTarget>) -> bool {
    let (Some(view), Ok(ai), Some(&mobs)) = (mob.view(), mob_ai::require(), MOBS.get()) else {
        return true;
    };
    let motion = if let Some(target) = target {
        if ai.navigation_waypoint(mob) != Some((target.position, target.speed))
            || (target.speed - 1.25).abs() > 1e-9
        {
            moddedmc_api::info("abi_flight invalid waypoint or speed");
        }
        let delta: [f64; 3] = std::array::from_fn(|i| target.position[i] - view.position[i]);
        let length = distance(target.position, view.position);
        delta.map(|v| v * 0.22 / length.max(0.22))
    } else {
        match mobs.state(mob).and_then(|s| s.first().copied()) {
            Some(2) => {
                moddedmc_api::info("abi_flight controller idle after pending stop");
                mobs.set_state(mob, &[3]);
            }
            Some(5) => {
                moddedmc_api::info("abi_flight controller idle after active stop");
                mobs.set_state(mob, &[6]);
            }
            _ => {}
        }
        [0.0; 3]
    };
    mob.change(&abi::EntityChange {
        mask: abi::SET_MOTION,
        motion,
        ..Default::default()
    });
    true
}

fn tick(_: World<'_>, mob: Entity<'_>) {
    let (Some(&life), Some(&mobs)) = (LIFE.get(), MOBS.get()) else {
        return;
    };
    if mobs.kind(mob) == Some(FLIGHT) {
        flight_tick(mob, mobs);
        return;
    }
    if mobs.kind(mob) == Some(SWIM) {
        let (Ok(ai), Some(view)) = (mob_ai::require(), mob.view()) else {
            return;
        };
        match mobs
            .state(mob)
            .and_then(|s| s.first().copied())
            .unwrap_or(0)
        {
            0 if ai.navigation_reaches(mob, SWIM_END, 0.5) == Some(true)
                && ai.walk_to(mob, SWIM_END, 1.0) =>
            {
                mobs.set_state(mob, &[1]);
                moddedmc_api::info("abi_swim requested route");
            }
            1 if distance(view.position, SWIM_END) < 2.0 => {
                ai.stop(mob);
                mobs.set_state(mob, &[2]);
                moddedmc_api::info("abi_swim reached underwater destination");
            }
            _ => {}
        }
        return;
    }
    let state = mobs.state(mob).unwrap_or_default();
    let next = match state.first().copied().unwrap_or(0) {
        0 if mob.view().is_some_and(|v| v.on_ground)
            && life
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
        if next == 1
            && let Ok(ai) = mob_ai::require()
        {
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
        let ai = mob_ai::require()?;
        for extension in [
            MobAiExtension::NavigatorSelection,
            MobAiExtension::NavigationQueries,
            MobAiExtension::RuntimeNavigator,
        ] {
            ai.require_extension(extension)?;
        }
        mobs::require_behavior()?;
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
        mobs.add_mob(
            reg,
            &Mob {
                id: FLIGHT,
                carrier: "minecraft:chicken",
                attributes: &[],
            },
        )?;
        LIFE.get().expect("lifecycle required").configure(
            reg,
            FLIGHT,
            carrier_behavior::EGG_LAYING | carrier_behavior::FLUTTER,
            Some(tick),
            None,
        )?;
        let ai = mob_ai::require().expect("mob AI required");
        ai.replace_goals(reg, FLIGHT)?;
        ai.configure_navigator(reg, FLIGHT, abi::MobNavigator::Flying)?;
        ai.on_goal(flight_goal)?;
        ai.add_goal(
            reg,
            &Goal {
                kind: FLIGHT,
                key: 1,
                priority: 1,
                controls: goal_control::MOVE,
            },
        )?;
        mobs::require_behavior()
            .expect("behavior required")
            .configure_move_control(reg, FLIGHT, flight_control)?;
        mobs.add_mob(
            reg,
            &Mob {
                id: SWIM,
                carrier: "minecraft:cod",
                attributes: &[],
            },
        )?;
        LIFE.get()
            .expect("lifecycle required")
            .configure(reg, SWIM, 0, Some(tick), None)?;
        ai.replace_goals(reg, SWIM)?;
        ai.configure_navigator(reg, SWIM, abi::MobNavigator::Swimming)?;
        reg.add_command("abi_lifecycle_spawn", "Spawn a lifecycle probe", 0)?;
        reg.add_command("abi_flight_spawn", "Spawn a flight probe", 1)?;
        reg.add_command("abi_swim_spawn", "Spawn a swimming probe", 2)?;
        moddedmc_api::info("abi_mob_lifecycle ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let (Some(player), Some(&mobs)) = (command.player, MOBS.get()) else {
            return 0;
        };
        let (kind, position, message) = match tag {
            1 => (FLIGHT, START, "abi_flight spawned"),
            2 => (SWIM, SWIM_START, "abi_swim spawned"),
            _ => (KIND, [1025.5, 105.1, 1025.5], "abi_mob_lifecycle spawned"),
        };
        let spawned = player
            .with_entity_context(|world, _| mobs.spawn(world, kind, position))
            .flatten()
            .is_some();
        if spawned {
            moddedmc_api::info(message);
        }
        i32::from(spawned)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_mob_lifecycle");
