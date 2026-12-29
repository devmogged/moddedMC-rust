use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    entities::{self, EntitiesExtension, Entity},
    mobs::{self, Mob, Mobs, MobsExtension},
};

const LOGICAL: &str = "abi_mob_persistence:probe";

struct Fixture;

fn selected(world: World<'_>, tag: &str, action: impl FnOnce(Entity<'_>) -> bool) -> bool {
    let Ok(entities) = entities::require() else {
        return false;
    };
    let ids: Vec<_> = entities
        .entities_matching(world, [2998., 158., 2998.], [3015., 166., 3012.], -1, 0)
        .into_iter()
        .filter(|&id| {
            entities.with_entity(world, id, |entity| entity.has_scoreboard_tag(tag)) == Some(true)
        })
        .collect();
    match ids.as_slice() {
        [id] => entities.with_entity(world, *id, action) == Some(true),
        _ => false,
    }
}

fn mob_operation(world: World<'_>, tag: &str, action: impl FnOnce(Entity<'_>) -> bool) -> bool {
    selected(world, tag, |entity| {
        matches!(entity.type_id(), "husk" | "minecraft:husk") && action(entity)
    })
}

fn rejected(mobs: Mobs, entity: Entity<'_>) -> bool {
    !mobs.make_persistent(entity)
        && !mobs.set_persistent(entity, true)
        && !mobs.set_persistent(entity, false)
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Carriers,
            EntitiesExtension::Player,
            EntitiesExtension::ScoreboardTags,
        ] {
            entities.require_extension(extension)?;
        }
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::Persistence)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        mobs::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_mob(
                reg,
                &Mob {
                    id: LOGICAL,
                    carrier: "minecraft:husk",
                    attributes: &[],
                },
            )?;
        reg.add_command(
            "persistence_set",
            "Set native flags on the five probe mobs",
            0,
        )?;
        reg.add_command(
            "persistence_clear",
            "Clear temporary and named probe flags",
            1,
        )?;
        reg.add_command(
            "persistence_clear_kept",
            "Clear the remaining explicit flag",
            2,
        )?;
        moddedmc_api::info("abi_mob_persistence ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = (|| {
            let player = command.player.as_ref()?;
            let mobs = mobs::require().ok()?;
            player.with_entity_context(|world, actor| match tag {
                0 => {
                    mob_operation(world, "explicit", |mob| {
                        mobs.set_persistent(mob, true) && mobs.set_persistent(mob, true)
                    }) && mob_operation(world, "legacy", |mob| mobs.make_persistent(mob))
                        && mob_operation(world, "temporary", |mob| mobs.set_persistent(mob, true))
                        && mob_operation(world, "named", |mob| mobs.set_persistent(mob, true))
                        && selected(world, "logical", |mob| {
                            mobs.kind(mob) == Some(LOGICAL) && mobs.set_persistent(mob, true)
                        })
                        && rejected(mobs, actor)
                        && selected(world, "nonmob", |entity| {
                            matches!(entity.type_id(), "armor_stand" | "minecraft:armor_stand")
                                && rejected(mobs, entity)
                        })
                }
                1 => {
                    mob_operation(world, "temporary", |mob| {
                        mobs.set_persistent(mob, false) && mobs.set_persistent(mob, false)
                    }) && mob_operation(world, "named", |mob| mobs.set_persistent(mob, false))
                        && selected(world, "logical", |mob| {
                            mobs.kind(mob) == Some(LOGICAL) && mobs.set_persistent(mob, false)
                        })
                }
                2 => mob_operation(world, "explicit", |mob| mobs.set_persistent(mob, false)),
                _ => false,
            })
        })()
        .unwrap_or(false);
        moddedmc_api::info(&format!("mob persistence tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_mob_persistence");
