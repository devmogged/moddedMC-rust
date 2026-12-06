use moddedmc_api::{
    RegistrationError, Registry,
    content::{self, Block, BlockMaterial, State},
};

const ANTHILL: &str = "alexsmobs:leafcutter_anthill";
const CHAMBER: &str = "alexsmobs:leafcutter_ant_chamber";
const CHAMBER_MODEL: &str = "alexsmobs:block/leafcutter_ant_chamber";
const RIPE_FUNGUS: u8 = 5;

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let base_state = State {
        properties: "",
        physical: "minecraft:dirt",
        model: "alexsmobs:block/leafcutter_anthill",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[],
    };
    content.add_block(
        registry,
        &Block {
            id: ANTHILL,
            display_name: "Leafcutter Anthill",
            entity: ANTHILL,
            item_model: base_state.model,
            states: std::slice::from_ref(&base_state),
        },
        None,
    )?;
    let states = (0..=RIPE_FUNGUS)
        .map(|age| format!("fungus={age}"))
        .collect::<Vec<_>>();
    let chamber = states
        .iter()
        .enumerate()
        .map(|(stage, properties)| State {
            properties,
            model: if stage == usize::from(RIPE_FUNGUS) {
                "alexsmobs:block/leafcutter_ant_chamber_fungus"
            } else {
                CHAMBER_MODEL
            },
            ..base_state
        })
        .collect::<Vec<_>>();
    content.add_block(
        registry,
        &Block {
            id: CHAMBER,
            display_name: "Leafcutter Ant Chamber",
            entity: "",
            item_model: CHAMBER_MODEL,
            states: &chamber,
        },
        None,
    )?;
    for (block, hardness) in [(ANTHILL, 0.75), (CHAMBER, 1.3)] {
        content.set_block_material(
            registry,
            block,
            &BlockMaterial {
                template: "minecraft:gravel",
                hardness: Some(hardness),
                map_color: (block == CHAMBER).then_some("dirt"),
            },
        )?;
    }
    Ok(())
}
