use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, content,
    fluid_world::{self, NativeFluidDefinition, NativeFluidProperties},
    items::{self, Item},
    services::fluid_handlers,
};

const SOURCE: &str = "native_fluid_fixture:oil";
const FLOWING: &str = "native_fluid_fixture:flowing_oil";
const BUCKET: &str = "native_fluid_fixture:oil_bucket";
const BLOCK: &str = "native_fluid_fixture:oil_block";
const PROPERTIES: NativeFluidProperties = NativeFluidProperties {
    viscosity: 2000,
    density: 1400,
    blast_resistance: 100.0,
    tint_rgb: 0xd4a33a,
    tick_delay: 15,
    level_decrease: 2,
    slope_find_distance: 6,
    source_conversion: true,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        fluid_world::require_native()?;
        fluid_world::require_registry()?;
        fluid_world::require_registration()?;
        fluid_world::require_geometry()?;
        fluid_world::require()?;
        let content = content::require()?;
        content.require_glass_render()?;
        content.require_extension(content::WorldExtension::FluidId)?;
        content::loaded_worlds::require()?;
        fluid_handlers::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: BUCKET,
                    display_name: "Oil Bucket",
                    carrier: "minecraft:water_bucket",
                    model: "minecraft:item/water_bucket",
                },
            )?;
        fluid_world::require_native()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(
                reg,
                NativeFluidDefinition {
                    source: SOURCE,
                    flowing: FLOWING,
                    block: BLOCK,
                    bucket: BUCKET,
                    still_texture: "minecraft:block/water_still",
                    flow_texture: "minecraft:block/water_flow",
                    properties: PROPERTIES,
                },
            )?;
        register_glass(reg)?;
        reg.add_command(
            "native_fluid_ids",
            "Check live fluid and bucket identities",
            0,
        )?;
        reg.add_command(
            "native_fluid_flow",
            "Check saved fluid cells and transfer",
            1,
        )
    }

    fn command(&self, tag: u64, _command: Command<'_>) -> i32 {
        let passed = if tag == 0 {
            identities().unwrap_or(false)
        } else {
            content::loaded_worlds::require()
                .ok()
                .and_then(|worlds| worlds.with_world("minecraft:overworld", cells))
                .flatten()
                .unwrap_or(false)
        };
        moddedmc_api::info(&format!("native_fluid probe={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn register_glass(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (name, display_name, model, translucent) in [
        ("clear_glass", "Clear Glass", "minecraft:block/glass", false),
        (
            "red_glass",
            "Red Glass",
            "minecraft:block/red_stained_glass",
            true,
        ),
        (
            "blue_glass",
            "Blue Glass",
            "minecraft:block/blue_stained_glass",
            true,
        ),
    ] {
        let id = format!("native_fluid_fixture:{name}");
        let state = |properties, y| content::State {
            properties,
            physical: "minecraft:glass",
            model,
            rotating_model: "",
            x: 0,
            y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        };
        content.add_block(
            reg,
            &content::Block {
                id: &id,
                display_name,
                entity: "",
                item_model: model,
                states: &[state("rotated=false", 0), state("rotated=true", 90)],
            },
            None,
        )?;
        content.set_glass_render(reg, &id, translucent)?;
    }
    Ok(())
}

fn identities() -> Option<bool> {
    let registry = fluid_world::require_registry().ok()?;
    let source = registry.registry_id(SOURCE)?;
    let flow = registry.registry_id(FLOWING)?;
    let pair = fluid_world::require_registration()
        .ok()?
        .by_bucket(BUCKET)?;
    let definition = fluid_world::require_native().ok()?.definition(FLOWING)?;
    moddedmc_api::info(&format!("native_fluid source_id={source} flow_id={flow}"));
    let water = registry.registry_id("minecraft:water")?;
    let flowing_water = registry.registry_id("minecraft:flowing_water")?;
    Some(
        source != flow
            && source > 4
            && flow > 4
            && registry.registry_name(source).as_deref() == Some(SOURCE)
            && registry.registry_name(flow).as_deref() == Some(FLOWING)
            && registry.registry_id("minecraft:empty") == Some(0)
            && water != flowing_water
            && registry.registry_name(water).as_deref() == Some("minecraft:water")
            && registry.registry_name(flowing_water).as_deref() == Some("minecraft:flowing_water")
            && registry
                .registry_id("native_fluid_fixture:missing")
                .is_none()
            && pair.source == SOURCE
            && pair.flowing == FLOWING
            && pair.bucket == BUCKET
            && definition.block == BLOCK
            && definition.still_texture == "minecraft:block/water_still"
            && definition.flow_texture == "minecraft:block/water_flow"
            && definition.properties == PROPERTIES,
    )
}

fn cells(world: content::World<'_>) -> Option<bool> {
    let fluid = fluid_world::require().ok()?;
    let geometry = fluid_world::require_geometry().ok()?;
    let handler = fluid_handlers::require().ok()?;
    let source = Pos { x: 0, y: 150, z: 0 };
    let flow = Pos { x: 1, ..source };
    let actual: Vec<_> = (0..=4)
        .map(|x| fluid.inspect(world, Pos { x, ..source }))
        .collect();
    moddedmc_api::info(&format!("native_fluid channel={actual:?}"));
    let tank = handler.tanks(world, source, 1)?;
    let source_state = fluid.inspect(world, source)?;
    let flowing = fluid.inspect(world, flow)?;
    let height = geometry.heights(world, flow)?;
    let content = content::require().ok()?;
    let source_type = world.fluid_id(source)?;
    let flowing_type = world.fluid_id(flow)?;
    moddedmc_api::info(&format!(
        "native_fluid source_type={source_type} flowing_type={flowing_type}"
    ));
    Some(
        source_state.source
            && source_state.liquid_block
            && !source_state.blocks_motion
            && source_state.fluid.as_deref() == Some(SOURCE)
            && !flowing.source
            && flowing.fluid.as_deref() == Some(SOURCE)
            && source_type == SOURCE
            && flowing_type == FLOWING
            && Some(flowing.state) == content.state("native_fluid_fixture:oil_block[level=2]")
            && (height.own - 6.0 / 9.0).abs() < f32::EPSILON
            && tank.len() == 1
            && tank[0].fluid == SOURCE
            && tank[0].amount == 1000
            && handler.extract(world, source, 1, SOURCE, 999, true) == 0
            && handler.extract(world, source, 1, SOURCE, 1000, true) == 1000
            && fluid.inspect(world, source)?.state == source_state.state,
    )
}

moddedmc_api::export_mod!(Fixture, id = "native_fluid_fixture");
