use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    block_physics::{self, BlockPhysics},
    content::{self, Block, BlockMaterial, Content, State},
};

const DEEPSLATE: &str = "minecraft:deepslate";
const HARDNESS: f32 = 3.5;
const BLAST_RESISTANCE: f32 = 10.0;
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
static CONTENT: OnceLock<Content> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();

struct AlexsCaves;

impl Mod for AlexsCaves {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_block_material()?;
        let _ = CONTENT.set(content);
        let _ = PHYSICS.set(block_physics::require()?);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
        let physics = *PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (id, name, block_model, item_model) in [
            (
                "alexscaves:galena",
                "Galena",
                "alexscaves:block/galena",
                "alexscaves:item/galena",
            ),
            (
                "alexscaves:packed_galena",
                "Packed Galena",
                "alexscaves:block/packed_galena",
                "alexscaves:item/packed_galena",
            ),
        ] {
            content.add_block(
                registry,
                &Block {
                    id,
                    display_name: name,
                    entity: "",
                    item_model,
                    states: &[State {
                        properties: "",
                        physical: DEEPSLATE,
                        model: block_model,
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: IDENTITY,
                        shape: &[],
                    }],
                },
                None,
            )?;
            content.set_block_material(
                registry,
                id,
                &BlockMaterial {
                    // Cake supplies the default harp instrument without an inherited mining tag.
                    template: "minecraft:cake",
                    hardness: None,
                    map_color: Some("color_purple"),
                },
            )?;
            physics.set(registry, id, HARDNESS, BLAST_RESISTANCE, true, DEEPSLATE)?;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(AlexsCaves, id = "alexscaves");
