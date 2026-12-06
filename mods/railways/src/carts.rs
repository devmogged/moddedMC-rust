use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    interaction::{UseOnBlock, UseResult},
    native_minecarts,
};

const BENCHCART: &str = "railways:benchcart";
const JUKEBOXCART: &str = "railways:jukeboxcart";

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    native_minecarts::require()?.require_block_use()
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let carts = native_minecarts::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    carts.register(registry, BENCHCART, "minecraft:crafting_table")?;
    carts.register(registry, JUKEBOXCART, "minecraft:jukebox")?;
    carts.enable_block_use(registry, BENCHCART)?;
    carts.enable_block_use(registry, JUKEBOXCART)
}

pub(super) fn place(context: &mut UseOnBlock<'_>) -> Option<UseResult> {
    if !matches!(context.item, BENCHCART | JUKEBOXCART) {
        return None;
    }
    let Some(player) = context.player.filter(|player| player.may_build()) else {
        return Some(UseResult::Fail);
    };
    let placed = context.stack.read().is_some_and(|stack| {
        native_minecarts::require().is_ok_and(|carts| {
            carts.place(
                context.world,
                player,
                context.position,
                context.item,
                &stack,
            )
        })
    });
    if !placed {
        return Some(UseResult::Fail);
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    Some(UseResult::Success)
}
