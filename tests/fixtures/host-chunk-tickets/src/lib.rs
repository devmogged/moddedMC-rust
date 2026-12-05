use std::sync::Mutex;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    chunks::{self, ChunkTicket},
    content::loaded_worlds,
    entities,
};

const OWNER: &str = "chunk_ticket_probe";
const DIMENSION: &str = "minecraft:overworld";
const DESTINATION: &str = "minecraft:the_nether";
static HELD: Mutex<Vec<ChunkTicket>> = Mutex::new(Vec::new());
static MOUNT: Mutex<Option<(i32, i32)>> = Mutex::new(None);

fn travel_probe(check: bool) -> bool {
    let (Ok(worlds), Ok(entities), Ok(travel)) = (
        loaded_worlds::require(),
        entities::require(),
        entities::require_dimension_travel(),
    ) else {
        return false;
    };
    let mut mount = MOUNT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if check {
        let Some((root, rider)) = *mount else {
            return false;
        };
        return worlds.with_world(DIMENSION, |world| {
            entities.with_entity(world, root, |_| ()).is_none()
                && entities.with_entity(world, rider, |_| ()).is_none()
        }) == Some(true)
            && worlds.with_world(DESTINATION, |world| {
                entities.with_entity(world, root, |e| e.has_scoreboard_tag("travel_root"))
                    == Some(true)
                    && entities.with_entity(world, rider, |e| e.vehicle()) == Some(Some(root))
            }) == Some(true);
    }
    worlds.with_world(DIMENSION, |world| {
        let ids = entities.entities_in(world, [1598.0, 98.0, 1598.0], [1603.0, 104.0, 1603.0], 0);
        let Some(root) = ids.iter().copied().find(|id| {
            entities.with_entity(world, *id, |e| e.has_scoreboard_tag("travel_root")) == Some(true)
        }) else {
            return false;
        };
        let Some(rider) = ids
            .iter()
            .copied()
            .find(|id| entities.with_entity(world, *id, |e| e.vehicle()) == Some(Some(root)))
        else {
            return false;
        };
        *mount = Some((root, rider));
        entities.with_entity(world, root, |entity| {
            let rejected = !travel.teleport(
                entity,
                "fixture:missing",
                [3200.5, 100.0, 3200.5],
                90.0,
                0.0,
                |_| {
                    moddedmc_api::info("unexpected missing dimension completion");
                },
            );
            rejected
                && travel.teleport(
                    entity,
                    DESTINATION,
                    [3200.5, 100.0, 3200.5],
                    90.0,
                    0.0,
                    |ok| {
                        moddedmc_api::info(&format!("dimension travel complete={ok}"));
                    },
                )
        }) == Some(true)
    }) == Some(true)
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        chunks::require_tickets(OWNER)?;
        loaded_worlds::require()?;
        entities::require()?;
        entities::require_dimension_travel()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        for (name, tag) in [
            ("ticket_acquire_probe", 0),
            ("ticket_release_probe", 1),
            ("ticket_travel_probe", 2),
            ("ticket_travel_check", 3),
        ] {
            registry.add_command(name, "Exercise chunk tickets", tag)?;
        }
        Ok(())
    }

    fn command(&self, tag: u64, _: Command<'_>) -> i32 {
        let Ok(tickets) = chunks::require_tickets(OWNER) else {
            return 0;
        };
        let mut held = HELD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let passed = match tag {
            0 => {
                let invalid = tickets
                    .acquire("fixture:missing", 100, 100, 0, false)
                    .is_none()
                    && tickets.acquire(DIMENSION, 100, 100, 9, false).is_none();
                held.extend(tickets.acquire(DIMENSION, 100, 100, 1, false));
                held.extend(tickets.acquire(DIMENSION, 100, 100, 0, true));
                invalid && held.len() == 2 && tickets.count() == 2
            }
            1 => {
                let released = held.pop().is_some();
                released && tickets.count() == held.len()
            }
            2 | 3 => travel_probe(tag == 3),
            _ => false,
        };
        moddedmc_api::info(&format!(
            "ticket probe tag={tag} count={} passed={passed}",
            tickets.count()
        ));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = OWNER);
