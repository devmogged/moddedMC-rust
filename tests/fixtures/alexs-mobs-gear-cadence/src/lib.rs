//! Monitors two real in-game speed modifiers against each player's native age.
//! No world writes, equipment changes, or actor creation.
use std::sync::Mutex;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, ContentEvent, World, WorldExtension},
    entities::{self, EntitiesExtension},
    equipment,
};

const PLAYERS: [&str; 2] = ["amber", "sienna"];
const BOOTS: &str = "alexsmobs:roadrunner_boots";

#[derive(Clone, Copy, Debug)]
struct Read {
    id: i32,
    age: i32,
    feet: [i32; 2],
    boots: bool,
    speed: f64,
}

impl Read {
    fn boosted(self) -> bool {
        (self.speed - (1. + f64::from(0.1_f32))).abs() < 1e-7
    }

    fn normal(self) -> bool {
        (self.speed - 1.).abs() < 1e-7
    }
}

#[derive(Clone, Copy, Debug)]
struct Expiry {
    age: i32,
    tick: u64,
}

struct Watch {
    initial: [Read; 2],
    previous: Option<[Read; 2]>,
    expiry: [Option<Expiry>; 2],
    seen: u8,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn reads(world: World<'_>) -> Option<[Read; 2]> {
    let es = entities::require().ok()?;
    let eq = equipment::require().ok()?;
    let mut subjects = [None, None];
    for id in es.players(world) {
        if let Some((index, read)) = es
            .with_entity(world, id, |entity| {
                let name = entity.display_name()?;
                let index = PLAYERS.iter().position(|name_| *name_ == name)?;
                let [x, _, z] = entity.view()?.position;
                Some((
                    index,
                    Read {
                        id,
                        age: entity.age()?,
                        feet: [x.floor() as i32, z.floor() as i32],
                        boots: eq.living_armor(entity)?[3] == BOOTS,
                        speed: entity.attribute_value("minecraft:movement_speed")?,
                    },
                ))
            })
            .flatten()
            && subjects[index].replace(read).is_some()
        {
            return None;
        }
    }
    let [Some(a), Some(b)] = subjects else {
        return None;
    };
    Some([a, b])
}

fn has_left_sand(index: usize, reading: Read) -> bool {
    if index == 0 {
        reading.boots && reading.feet == [1035, 1027]
    } else {
        !reading.boots && reading.feet == [1031, 1027]
    }
}

fn tick(world: World<'_>, tick: u64, _events: &[ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let mut slot = WATCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(watch) = slot.as_mut() else { return };
    let Some(current) = reads(world) else {
        *slot = None;
        moddedmc_api::info("am_gear unavailable: could not read both exact players");
        return;
    };
    let continuous = current.iter().enumerate().all(|(i, value)| {
        value.id == watch.initial[i].id
            && watch
                .previous
                .is_none_or(|last| value.age == last[i].age + 1)
    });
    if !continuous {
        moddedmc_api::info(&format!(
            "am_gear discontinuity: {:?} -> {current:?}",
            watch.previous
        ));
        *slot = None;
        return;
    }
    watch.previous = Some(current);
    watch.seen += 1;
    for (i, read) in current.into_iter().enumerate() {
        if watch.expiry[i].is_none() && read.normal() {
            if !has_left_sand(i, read) {
                moddedmc_api::info(&format!(
                    "am_gear lost bonus before trigger: {} {read:?}",
                    PLAYERS[i]
                ));
                *slot = None;
                return;
            }
            watch.expiry[i] = Some(Expiry {
                age: read.age,
                tick,
            });
        }
    }
    if let [Some(a), Some(b)] = watch.expiry {
        // One process's fixture callback can read immediately before or after
        // the mod callback, so the first visible transition may lag one tick.
        let local = |age: i32| (0..=1).contains(&age.rem_euclid(25));
        let passed = local(a.age) && local(b.age) && a.tick != b.tick;
        moddedmc_api::info(&format!(
            "am_gear cadence a_age={} a_tick={} b_age={} b_tick={} passed={passed}",
            a.age, a.tick, b.age, b.tick
        ));
        *slot = None;
    } else if watch.seen >= 60 {
        moddedmc_api::info(&format!(
            "am_gear timed out at {current:?}; expiries {:?}",
            watch.expiry
        ));
        *slot = None;
    }
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::Dimension)?;
        let api = entities::require()?;
        for ext in [
            EntitiesExtension::Movement,
            EntitiesExtension::Players,
            EntitiesExtension::DisplayName,
            EntitiesExtension::CombatEffects,
        ] {
            api.require_extension(ext)?;
        }
        equipment::require()?.require_living_armor()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("am_gear_arm", "Observe two Roadrunner speed expiries", 0)?;
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)
    }

    fn command(&self, _tag: u64, cmd: Command<'_>) -> i32 {
        let Some(world) = content::require()
            .ok()
            .and_then(|api| api.command_world(&cmd))
        else {
            return 0;
        };
        let Some([a, b]) = reads(world) else {
            cmd.reply("am_gear players unavailable");
            return 0;
        };
        let separation = (a.age - b.age).rem_euclid(25);
        if a.feet != [1027, 1027]
            || b.feet != [1031, 1027]
            || !a.boots
            || !b.boots
            || !a.boosted()
            || !b.boosted()
            || !(3..=22).contains(&separation)
        {
            cmd.reply(&format!(
                "am_gear not ready: {a:?} {b:?}, phase separation {separation}"
            ));
            return 0;
        }
        let mut watch = WATCH
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if watch.is_none() {
            *watch = Some(Watch {
                initial: [a, b],
                previous: None,
                expiry: [None, None],
                seen: 0,
            });
        }
        moddedmc_api::info(&format!("am_gear armed a_age={} b_age={}", a.age, b.age));
        cmd.reply("am_gear armed");
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "alexs-mobs-gear-cadence");
