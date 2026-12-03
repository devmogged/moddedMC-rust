use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry, content,
    interaction::{self, BlockAttackStart, InteractionExtension},
};

fn attack(event: &BlockAttackStart<'_>) -> bool {
    let Ok(content) = content::require() else {
        return false;
    };
    if content.state("minecraft:dirt") != Some(event.state) {
        return false;
    }
    let handled = event.face == 3;
    moddedmc_api::info(&format!(
        "attack_start x={} face={} sneaking={} held={} handled={}",
        event.position.x,
        event.face,
        event.sneaking,
        !event.stack_nbt.is_empty(),
        handled,
    ));
    handled
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        moddedmc_api::entities::require()?;
        interaction::require()?.require_extension(InteractionExtension::BlockAttackStart)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_block_attack_start(reg, attack)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_attack_start");
