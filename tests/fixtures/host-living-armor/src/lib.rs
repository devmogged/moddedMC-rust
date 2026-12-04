use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, content,
    entities::{self, EntitiesExtension},
    equipment, stacks,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?.require_extension(EntitiesExtension::Movement)?;
        let equipment = equipment::require()?;
        equipment.require_living_armor()?;
        equipment.require_living_hands()?;
        stacks::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_living_armor", "Verify living armor reads", 0)
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let result = check(&command).unwrap_or(false);
        moddedmc_api::info(&format!("abi living armor passed={result}"));
        i32::from(result)
    }
}

fn check(command: &Command<'_>) -> Option<bool> {
    let world = content::require().ok()?.command_world(command)?;
    let entities = entities::require().ok()?;
    let equipment = equipment::require().ok()?;
    let stacks = stacks::require().ok()?;
    let mut player = false;
    let mut zombie = false;
    let mut boat = false;
    for id in entities.entities_in(world, [3000., 299., 3000.], [3010., 307., 3010.], 0) {
        entities.with_entity(world, id, |entity| {
            let armor = equipment.living_armor(entity);
            let old = equipment.worn_armor(entity);
            let hand = |main_hand| {
                let item = equipment.living_held_item(entity, main_hand);
                let count = equipment
                    .living_held_stack(entity, main_hand)
                    .and_then(|bytes| stacks.info(&bytes))
                    .map(|info| info.count);
                (item, count)
            };
            let main = hand(true);
            let offhand = hand(false);
            moddedmc_api::info(&format!(
                "abi armor {} {armor:?} old={old:?}",
                entity.type_id()
            ));
            match entity.type_id() {
                "minecraft:player" | "player" => {
                    player = armor.as_ref().is_some_and(|ids| {
                        ids == &[
                            "minecraft:iron_helmet",
                            "minecraft:air",
                            "minecraft:air",
                            "minecraft:leather_boots",
                        ]
                    }) && old == armor
                        && main == (Some("minecraft:stick".to_owned()), Some(4))
                        && offhand == (None, None);
                }
                "minecraft:zombie" | "zombie" => {
                    zombie = armor.as_ref().is_some_and(|ids| {
                        ids == &[
                            "minecraft:golden_helmet",
                            "minecraft:iron_chestplate",
                            "minecraft:air",
                            "minecraft:air",
                        ]
                    }) && old.is_none()
                        && main == (Some("minecraft:apple".to_owned()), Some(3))
                        && offhand == (Some("minecraft:torch".to_owned()), Some(2));
                }
                "minecraft:oak_boat" | "oak_boat" => {
                    boat = armor.is_none()
                        && old.is_none()
                        && main == (None, None)
                        && offhand == (None, None);
                }
                _ => {}
            }
        });
    }
    Some(player && zombie && boat)
}

moddedmc_api::export_mod!(Fixture);
