use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content,
    entities::{self, EntitiesExtension},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Carriers,
            EntitiesExtension::Player,
            EntitiesExtension::EntityEvents,
            EntitiesExtension::DisplayName,
        ] {
            entities.require_extension(extension)?;
        }
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("name_probe_initial", "Read and rename a native entity", 0)?;
        reg.add_command(
            "name_probe_restart",
            "Read persisted native entity names",
            1,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .as_ref()
            .and_then(|player| {
                player.with_entity_context(|world, actor| {
                    let entities = entities::require().ok()?;
                    let player_name = actor.display_name()?;
                    let mut names = Vec::new();
                    let mut renamed = false;
                    for id in
                        entities.entities_matching(world, [-6., 145., -6.], [6., 156., 6.], -1, 0)
                    {
                        let result = entities.with_entity(world, id, |entity| {
                            if !matches!(entity.type_id(), "pig" | "minecraft:pig") {
                                return None;
                            }
                            let name = entity.display_name()?;
                            if tag == 0 && name == "Copper" {
                                let changed = entity.set_custom_name(
                                    r#"{"text":"Brass","color":"gold","extra":[{"text":" \u96ea"}]}"#,
                                ) == Some(true);
                                renamed = changed
                                    && name == "Copper"
                                    && entity.display_name().as_deref() == Some("Brass 雪");
                            }
                            Some(name)
                        });
                        if let Some(Some(name)) = result {
                            names.push(name);
                        }
                    }
                    names.sort();
                    let correct_player = player_name == player.name()
                        && matches!(player_name.as_str(), "tester" | "TestClient");
                    moddedmc_api::info(&format!(
                        "entity names player={player_name} names={names:?} renamed={renamed}"
                    ));
                    Some(
                        correct_player
                            && match tag {
                                0 => names == ["Copper", "Pig"] && renamed,
                                1 => names == ["Brass 雪", "Pig"],
                                _ => false,
                            },
                    )
                })
            })
            .flatten()
            .unwrap_or(false);
        moddedmc_api::info(&format!("entity name tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "entity_name_probe");
