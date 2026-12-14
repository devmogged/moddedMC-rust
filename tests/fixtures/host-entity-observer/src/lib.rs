//! Scenario probes for age-sensitive goals and game events produced by registered mobs.
use std::sync::Mutex;

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Node},
    content::{self, ContentEvent, World},
    entities::{self, EntitiesExtension},
    mobs,
};

struct Fixture;

struct Listener {
    dimension: &'static str,
    id: i32,
    uuid: [u8; 16],
    cursor: u64,
}

static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);

fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let mut guard = LISTENER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(listener) = guard.as_mut() else {
        return;
    };
    if world.dimension_id() != Some(listener.dimension) {
        return;
    }
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    entities.with_entity(world, listener.id, |mob| {
        if mobs.uuid(mob) != Some(listener.uuid) {
            return;
        }
        let Some((cursor, events)) = entities.game_events(world, mob, 16., listener.cursor) else {
            return;
        };
        listener.cursor = cursor;
        for event in events {
            if event.source == Some((listener.id, listener.uuid))
                && let Some(kind) = mobs.kind(mob)
            {
                moddedmc_api::info(&format!("abi event {kind} {}", event.kind));
            }
        }
    });
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        commands::require()?;
        content::require()?;
        mobs::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Senses)?;
        entities.require_extension(EntitiesExtension::PerceptionState)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let commands = commands::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (name, description, tag) in [
            ("abi_age", "Sample both entity age fields", 0),
            ("abi_observe", "Report game events emitted by this mob", 1),
        ] {
            commands.add(
                reg,
                name,
                description,
                2,
                &[Node {
                    parent: None,
                    name: "subject",
                    argument: Argument::Entity,
                    tag: Some(tag),
                }],
            )?;
        }
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)
    }

    fn command(&self, tag: u64, cmd: Command<'_>) -> i32 {
        let (Ok(commands), Ok(entities), Ok(mobs)) =
            (commands::require(), entities::require(), mobs::require())
        else {
            return 0;
        };
        let mut result = 0;
        commands.select(&cmd, "subject", Argument::Entity, |world, entity, _| {
            if tag == 0 {
                if let (Some(age), Some(state)) = (entity.age(), entity.perception_state()) {
                    moddedmc_api::info(&format!("abi age {age} perception {}", state.age));
                    result = 1;
                }
            } else if let (Some(dimension), Some(kind), Some(uuid), Some((cursor, _))) = (
                world.dimension_id(),
                mobs.kind(entity),
                mobs.uuid(entity),
                entities.game_events(world, entity, 16., 0),
            ) {
                *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Listener {
                    dimension,
                    id: entity.id(),
                    uuid,
                    cursor,
                });
                moddedmc_api::info(&format!("abi observing {kind}"));
                result = 1;
            }
        });
        result
    }
}

moddedmc_api::export_mod!(Fixture);
