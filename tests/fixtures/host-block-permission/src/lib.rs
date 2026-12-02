use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, State, WorldExtension},
    entities::{self, EntitiesExtension},
    interaction::{self, InteractionExtension, PlayerBlockAction, PlayerBlockPermission},
};

const ID: &str = "abi_permission:ledger";

fn permission(event: &PlayerBlockPermission<'_>) -> bool {
    let api = content::require().unwrap();
    let Some(player) = event.player.as_player() else {
        return false;
    };
    let placing = event.action == PlayerBlockAction::Place;
    let mut states = [u32::MAX; 2];
    let neighbor = Pos {
        x: event.position.x - 1,
        ..event.position
    };
    let loaded = event.world.read(&[event.position, neighbor], &mut states);
    let block_entity = event.world.block_entity(event.position).is_some();
    let valid = loaded
        && api.state(ID) == Some(event.state)
        && api.state(ID) == Some(states[1])
        && if placing {
            api.state("minecraft:air") == Some(states[0]) && !block_entity
        } else {
            api.state(ID) == Some(states[0]) && block_entity
        };
    let allow = valid && player.name() == "tester";
    moddedmc_api::info(&format!(
        "block permission player={} action={:?} creative={} valid={} allow={}",
        player.name(),
        event.action,
        event.creative,
        valid,
        allow
    ));
    allow
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::BlockEntities)?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::PlayerPlaced)?;
        interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
        interaction.require_extension(InteractionExtension::PlayerDestroyed)?;
        interaction.require_extension(InteractionExtension::PlayerBlockPermission)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: ID,
                display_name: "Permission Ledger",
                entity: ID,
                item_model: "minecraft:item/dirt",
                states: &[State {
                    properties: "",
                    physical: "minecraft:dirt",
                    model: "minecraft:block/dirt",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        let interaction = interaction::require().unwrap();
        interaction.on_player_block_permission(reg, permission)?;
        interaction.on_player_placed(reg, |_, _, _, _| moddedmc_api::info("permission placed"))?;
        interaction
            .on_player_will_destroy(reg, |_| moddedmc_api::info("permission will destroy"))?;
        interaction.on_player_destroyed(reg, |_| moddedmc_api::info("permission destroyed"))
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_permission");
