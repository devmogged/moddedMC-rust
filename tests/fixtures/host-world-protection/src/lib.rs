use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content, entities,
    interaction::{self, ExplosionBlocks, InteractionExtension, PlayerBlockPermission},
};

fn protected(pos: Pos) -> bool {
    pos.x == 3100 && pos.y == 300 && pos.z == 3100
}

fn permission(event: &PlayerBlockPermission<'_>, _: bool) -> bool {
    let allow = !protected(event.position);
    moddedmc_api::info(&format!(
        "global protection action={:?} x={} allow={allow}",
        event.action, event.position.x
    ));
    allow
}

fn blast(event: &mut ExplosionBlocks<'_>) {
    let mut removed = false;
    event.retain(|pos| {
        let allow = !protected(pos);
        removed |= !allow;
        allow
    });
    moddedmc_api::info(&format!("global blast removed={removed}"));
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        entities::require()?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::GlobalBlockPermission)?;
        interaction.require_extension(InteractionExtension::ExplosionBlocks)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let interaction = interaction::require().unwrap();
        interaction.on_global_block_permission(reg, permission)?;
        interaction.on_explosion_blocks(reg, blast)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_world_protection");
