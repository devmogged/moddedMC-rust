//! Query the genuine effective defaults of two actual saved player stacks.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Commands, Node},
    content::{self, Content},
    entities::{self, Entities, EntitiesExtension},
    stacks::{self, ItemStacks, StacksExtension},
};
use std::sync::OnceLock;
static APIS: OnceLock<(Content, Commands, Entities, ItemStacks)> = OnceLock::new();

struct MoopProbe;
impl Mod for MoopProbe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        let stacks = stacks::require()?;
        stacks.require_extension(StacksExtension::Component)?;
        let _ = APIS.set((content::require()?, commands::require()?, entities, stacks));
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let &(_, commands, _, _) = APIS.get().ok_or(RegistrationError::InvalidDefinition)?;
        commands.add(
            reg,
            "moopfoodprobe",
            "Inspect two fixed actual test inventory stacks",
            4,
            &[Node {
                parent: None,
                name: "inspect",
                argument: Argument::Literal,
                tag: Some(1),
            }],
        )
    }
    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag != 1 {
            return 0;
        }
        let Some(&(content, _, entities, stacks)) = APIS.get() else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        let players = entities.players(world);
        let [id] = players.as_slice() else {
            return 0;
        };
        let result = entities.with_entity(world, *id, |player| {
            for slot in [0, 1] {
                let stack = player.player_inventory_stack(slot)?;
                let info = stacks.info(&stack)?;
                command.reply(&format!(
                    "moop defaults slot={slot} count={} max={} food={} bucket_data={} consumable={}",
                    info.count, info.max_count,
                    stacks.component(&stack, "minecraft:food").is_some(),
                    stacks.component(&stack, "minecraft:bucket_entity_data").is_some(),
                    stacks.component(&stack, "minecraft:consumable").is_some(),
                ));
            }
            Some(2)
        });
        result.flatten().unwrap_or_default()
    }
}
moddedmc_api::export_mod!(MoopProbe);
