use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Block, State},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        content.add_block(
            reg,
            &Block {
                id: "whole_zip_probe:sample",
                display_name: "Archive fallback fixture",
                entity: "",
                item_model: "whole_zip_probe:block/sample",
                states: &[State {
                    properties: "",
                    physical: "minecraft:stone",
                    model: "whole_zip_probe:block/sample",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture);
