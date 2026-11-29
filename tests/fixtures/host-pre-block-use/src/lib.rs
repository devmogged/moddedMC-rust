//! Exercise both item callback phases with a real player packet.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, State, UPDATE_ALL},
    interaction::{self, BlockUseResult, InteractionExtension, UseOnBlock, UseResult},
    items::{self, Item},
};

static CONTENT: OnceLock<Content> = OnceLock::new();

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let _ = CONTENT.set(content::require()?);
        interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        items::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        CONTENT.get().unwrap().add_block(
            reg,
            &Block {
                id: "host_fixture:lectern",
                display_name: "Test lectern",
                entity: "",
                item_model: "",
                states: &[State {
                    properties: "",
                    physical: "minecraft:lectern[facing=north,has_book=false,powered=false]",
                    model: "minecraft:block/lectern",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: "host_fixture:controller",
                    display_name: "Test controller",
                    carrier: "minecraft:stick",
                    model: "minecraft:item/stick",
                },
            )?;
        let interaction =
            interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        interaction.on_pre_use_on_block(reg, before_block)?;
        interaction.on_use_block(reg, |_| {
            moddedmc_api::info("custom lectern block-use");
            BlockUseResult::Consume
        })?;
        interaction.on_use_on_block(reg, after_block)
    }
}

fn before_block(use_on: &mut UseOnBlock<'_>) -> UseResult {
    let Some(content) = CONTENT.get() else {
        return UseResult::Fail;
    };
    let mut state = [0];
    if !use_on.world.read(&[use_on.position], &mut state) {
        return UseResult::Fail;
    }
    if content.state("minecraft:lectern[facing=north,has_book=false,powered=false]")
        == Some(state[0])
        || (use_on.sneaking && content.state("host_fixture:lectern") == Some(state[0]))
    {
        let Some(marker) = content.state("minecraft:gold_block") else {
            return UseResult::Fail;
        };
        if use_on.world.write(&[BlockUpdate {
            position: use_on.position,
            state: marker,
            flags: UPDATE_ALL,
        }]) != 1
        {
            return UseResult::Fail;
        }
        if !use_on.creative {
            use_on.stack.shrink(1);
        }
        moddedmc_api::info(&format!(
            "pre-use handled x={} sneak={} remaining={}",
            use_on.position.x,
            use_on.sneaking,
            use_on.stack.count()
        ));
        return UseResult::Success;
    }
    if content.state("minecraft:diamond_block") == Some(state[0]) {
        moddedmc_api::info("pre-use failed");
        return UseResult::Fail;
    }
    moddedmc_api::info(&format!("pre-use passed x={}", use_on.position.x));
    UseResult::Pass
}

fn after_block(use_on: &mut UseOnBlock<'_>) -> UseResult {
    moddedmc_api::info(&format!("late-use x={}", use_on.position.x));
    UseResult::Success
}

moddedmc_api::export_mod!(Fixture);
