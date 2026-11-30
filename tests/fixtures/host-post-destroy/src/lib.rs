use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::UPDATE_ALL,
    content::{self, Block, BlockUpdate, State},
    interaction::{self, InteractionExtension, PlayerDestroyed},
};

const ID: &str = "abi_destroy:reactor";

fn destroyed(event: &PlayerDestroyed<'_>) {
    let api = content::require().unwrap();
    let mut state = [u32::MAX];
    let valid = event.player.is_some()
        && api.state(ID) == Some(event.state)
        && event.world.read(&[event.position], &mut state)
        && api.state("minecraft:air") == Some(state[0]);
    let marker = if event.creative {
        "minecraft:gold_block"
    } else {
        "minecraft:iron_block"
    };
    let wrote = valid
        && event.world.write(&[BlockUpdate {
            position: event.position,
            state: api.state(marker).unwrap(),
            flags: UPDATE_ALL,
        }]) == 1;
    moddedmc_api::info(&format!(
        "post_destroy x={} creative={} valid={} wrote={}",
        event.position.x, event.creative, valid, wrote
    ));
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        moddedmc_api::entities::require()?;
        interaction::require()?.require_extension(InteractionExtension::PlayerDestroyed)
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: ID,
                display_name: "Reactor",
                entity: "",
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
        interaction::require()
            .unwrap()
            .on_player_destroyed(reg, destroyed)
    }
}
moddedmc_api::export_mod!(Fixture, id = "abi_destroy");
