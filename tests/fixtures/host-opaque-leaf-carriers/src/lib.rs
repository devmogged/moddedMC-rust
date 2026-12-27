use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    block_physics::{self, StatePredicates},
    content::{self, Block, State},
};

struct Fixture;

const fn state(properties: &'static str, model: &'static str) -> State<'static> {
    State {
        properties,
        physical: "minecraft:stone",
        model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[],
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        block_physics::require()?.require_state_predicates()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        content.add_block(
            reg,
            &Block {
                id: "abi_opaque_leaves:opaque",
                display_name: "Opaque Leaf Carrier Probe",
                entity: "",
                item_model: "minecraft:item/stone",
                states: &[state("", "minecraft:block/stone")],
            },
            None,
        )?;
        // The two states have the same physical template, model and shape. Their
        // effective predicates differ, forcing the shared wire vote to fail closed.
        content.add_block(
            reg,
            &Block {
                id: "abi_opaque_leaves:conflict",
                display_name: "Conflicting Leaf Carrier Probe",
                entity: "",
                item_model: "minecraft:item/dirt",
                states: &[
                    state("mode=opaque", "minecraft:block/dirt"),
                    state("mode=clear", "minecraft:block/dirt"),
                ],
            },
            None,
        )?;
        block_physics::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .set_state_predicates(
                reg,
                "abi_opaque_leaves:conflict[mode=clear]",
                StatePredicates {
                    opacity: Some(0),
                    solid_render: Some(false),
                    can_occlude: Some(false),
                    ..StatePredicates::default()
                },
            )?;
        moddedmc_api::info("opaque-leaf probe registered one opaque and two conflicting states");
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_opaque_leaves");
