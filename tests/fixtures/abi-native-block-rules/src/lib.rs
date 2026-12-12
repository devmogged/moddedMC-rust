use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, State, World},
    entities::{self, EntitiesExtension, Entity},
    native_block_rules::{self, SupportCheck},
    player_block_placements, stacks,
};

struct Fixture;
const BLOCK: &str = "abi_native_block_rules:placement_probe";

fn placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32, main_hand: bool) {
    let Ok(content) = content::require() else {
        return;
    };
    let Some(block) = content.describe_state(state) else {
        return;
    };
    let slot = if main_hand {
        player.player_selected_slot()
    } else {
        Some(40)
    };
    let remaining = slot
        .and_then(|slot| player.player_inventory_stack(slot))
        .and_then(|bytes| stacks::require().ok()?.info(&bytes))
        .map_or(0, |stack| stack.count);
    let mut actual = [content::UNLOADED_STATE];
    let correct = world.read(&[pos], &mut actual) && actual == [state];
    moddedmc_api::info(&format!(
        "abi placement {} {} {} {block} main={main_hand} remaining={remaining} matches={correct}",
        pos.x, pos.y, pos.z,
    ));
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        native_block_rules::require_survival()?;
        player_block_placements::require()?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        stacks::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let rules = native_block_rules::require_survival()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        rules.support(
            reg,
            SupportCheck::ConcreteHardening,
            "minecraft:magma_block",
            false,
        )?;
        rules.support(
            reg,
            SupportCheck::FloorCoralMoisture,
            "minecraft:emerald_block",
            true,
        )?;
        for check in [
            SupportCheck::FloorCoralMoisture,
            SupportCheck::FloorCoralSurvival,
        ] {
            rules.support(reg, check, "minecraft:cactus", true)?;
        }
        rules.sponge_limits(reg, 1, 1)?;
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        content.add_block(
            reg,
            &Block {
                id: BLOCK,
                display_name: "Placement Probe",
                entity: "",
                item_model: "minecraft:item/stone",
                states: &[State {
                    properties: "",
                    physical: "minecraft:stone",
                    model: "minecraft:block/stone",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        player_block_placements::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .observe(reg, placed)?;
        moddedmc_api::info("abi_native_block_rules ready");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_native_block_rules");
