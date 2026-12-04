use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    entities::{self, Entity},
    equipment, mob_ai,
};

fn is_zombie(entity: Entity<'_>) -> bool {
    matches!(entity.type_id(), "minecraft:zombie" | "zombie")
}

fn protected(entity: Entity<'_>) -> bool {
    equipment::require()
        .unwrap()
        .living_armor(entity)
        .is_some_and(|armor| armor[0] == "minecraft:iron_helmet")
}

fn veto(_: World<'_>, mob: Entity<'_>, candidate: Entity<'_>, reason: u32) -> bool {
    let allow = !is_zombie(mob) || !protected(candidate);
    if !allow {
        moddedmc_api::info(&format!("abi target veto denied reason={reason}"));
    }
    allow
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?;
        equipment::require()?.require_living_armor()?;
        mob_ai::require()?;
        mob_ai::require_target_veto()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        mob_ai::require_target_veto().unwrap().register(reg, veto)?;
        reg.add_command("abi_target_veto", "Verify native target admission", 0)
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let result = check(&command).unwrap_or(false);
        moddedmc_api::info(&format!("abi target veto passed={result}"));
        i32::from(result)
    }
}

fn check(command: &Command<'_>) -> Option<bool> {
    let world = content::require().ok()?.command_world(command)?;
    let entities = entities::require().ok()?;
    let ai = mob_ai::require().ok()?;
    let mut player = None;
    let mut zombie = None;
    let mut cow = None;
    for id in entities.entities_in(world, [3000., 299., 3000.], [3010., 307., 3010.], 0) {
        entities.with_entity(world, id, |entity| {
            if is_zombie(entity) {
                zombie = Some(id);
            } else if matches!(entity.type_id(), "minecraft:cow" | "cow") {
                cow = Some(id);
            } else if matches!(entity.type_id(), "minecraft:player" | "player") {
                player = Some((id, protected(entity)));
            }
        });
    }
    let (player, protected) = player?;
    let cow = cow?;
    entities.with_entity(world, zombie?, |mob| {
        let before = ai.target(mob);
        if protected {
            let denied_from_none = before.is_none()
                && !ai.set_target(world, mob, Some(player))
                && ai.target(mob).is_none();
            let retained_previous = ai.set_target(world, mob, Some(cow))
                && ai.target(mob) == Some(cow)
                && !ai.set_target(world, mob, Some(player))
                && ai.target(mob) == Some(cow);
            let cleared = ai.set_target(world, mob, None) && ai.target(mob).is_none();
            denied_from_none && retained_previous && cleared
        } else {
            before == Some(player)
        }
    })
}

moddedmc_api::export_mod!(Fixture);
