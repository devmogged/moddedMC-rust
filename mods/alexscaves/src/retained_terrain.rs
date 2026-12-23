use moddedmc_api::{RegistrationError, Registry, content::placement::Context, fluid_world};

pub(crate) const SODA: &str = "alexscaves:purple_soda";
pub(crate) const ACID: &str = "alexscaves:acid";

pub(crate) fn register(
    registry: &mut Registry<'_>,
    id: &str,
    family: &str,
    properties: impl Fn(u8) -> String,
) -> Result<(), RegistrationError> {
    let Ok(sources) = fluid_world::require_retained_sources() else {
        return Ok(());
    };
    let dry = format!("{id}[{}]", properties(0));
    for (liquid, still) in [(1, "minecraft:water"), (2, family)] {
        let wet = format!("{id}[{}]", properties(liquid));
        sources.register(registry, &dry, &wet, still)?;
    }
    Ok(())
}

/// Only a real loaded source at the replaced cell seeds a custom retained state.
pub(crate) fn placing(context: &Context<'_>, family: &str) -> u8 {
    if context.hit.water_source {
        return 1;
    }
    if fluid_world::require_retained_sources().is_ok()
        && fluid_world::require()
            .ok()
            .and_then(|fluids| fluids.inspect(context.world, context.hit.position))
            .is_some_and(|cell| {
                cell.liquid_block && cell.source && cell.fluid.as_deref() == Some(family)
            })
    {
        2
    } else {
        0
    }
}
