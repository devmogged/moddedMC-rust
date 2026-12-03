//! Test-only resource-pack model probe; never shipped in a production pack.
use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry, content};

struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require().map(|_| ())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        content.add_block(
            registry,
            &content::Block {
                id: "client_model_probe:probe",
                display_name: "Client Model Probe",
                entity: "",
                item_model: "client_model_probe:item/probe",
                states: &[content::State {
                    properties: "",
                    physical: "minecraft:coal_block",
                    model: "client_model_probe:block/probe",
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

moddedmc_api::export_mod!(Probe);
