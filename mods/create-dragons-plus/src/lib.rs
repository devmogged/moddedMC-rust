//! Native dye fluids, Fluid Hatch and Blaze upgrade template from Create: Dragons Plus.
//! The recipes and tags come from Fabric 1.11.9 (Modrinth dvnIbsev), LGPL-3.0-or-later.
//! The importer converts Fabric droplets to mB and selects the enabled vanilla colors.
//! Upstream source: <https://github.com/DragonsPlusMinecraft/CreateDragonsPlus>.

use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, World},
    fluid_world::{
        self, NativeFluidDefinitionV2, NativeFluidProperties, NativeFluidPropertiesV2,
        VaporizeBucket,
    },
    interaction::{self, BlockUseResult, InteractionExtension},
    items::{self, Item},
    services::create_fluid_tanks::{self, Hatch},
};

mod release_conditions;
mod release_fluids;
mod template;

struct DragonsPlus;

const HATCH: Hatch = Hatch("create_dragons_plus:fluid_hatch");

impl Mod for DragonsPlus {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        release_conditions::start()?;
        moddedmc_api::container_loot::require()?;
        fluid_world::require()?;
        fluid_world::require_placement()?;
        fluid_world::require_bucket_vaporize()?;
        items::require()?;
        items::require_defaults()?;
        content::require()?.require_replaced()?;
        content::placement::require()?;
        create_fluid_tanks::require()?.require_hatch_callbacks()?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        release_conditions::register(registry)?;
        template::register(registry)?;
        let missing = |_| RegistrationError::InvalidDefinition;
        let content = content::require().map_err(missing)?;
        HATCH.register(content, registry, "Fluid Hatch")?;
        interaction::require()
            .map_err(missing)?
            .on_use_block(registry, |ctx| {
                create_fluid_tanks::require()
                    .map_or(BlockUseResult::Fail, |tanks| tanks.use_hatch(ctx))
            })?;
        content.on_replaced(registry, |world, event| {
            if !matches!(
                event.reason,
                content::UNLOADED | content::MOVED_STATE_CHANGED
            ) && let Ok(content) = content::require()
                && HATCH.facing(content, event.previous).is_some()
                && HATCH.facing(content, event.state).is_none()
                && let Ok(tanks) = create_fluid_tanks::require()
            {
                tanks.replaced_hatch(world, event);
            }
        })?;
        let fluids = fluid_world::require_placement().map_err(missing)?;
        let vaporize = fluid_world::require_bucket_vaporize().map_err(missing)?;
        let items = items::require().map_err(missing)?;
        let defaults = items::require_defaults().map_err(missing)?;
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "components": { "minecraft:max_stack_size": 1 },
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        let [still, flow] =
            release_fluids::TEXTURES.map(|path| format!("create_dragons_plus:{path}"));
        for &(source, flowing, bucket, label, tint) in release_fluids::FLUIDS {
            let (_, path) = bucket
                .split_once(':')
                .ok_or(RegistrationError::InvalidDefinition)?;
            defaults.add_item(
                registry,
                &Item {
                    id: bucket,
                    display_name: label,
                    carrier: "minecraft:paper",
                    model: &format!("create_dragons_plus:item/{path}"),
                },
                &stack,
            )?;
            fluids.register(
                registry,
                NativeFluidDefinitionV2 {
                    source,
                    flowing,
                    block: source,
                    bucket,
                    still_texture: &still,
                    flow_texture: &flow,
                    properties: NativeFluidPropertiesV2 {
                        base: NativeFluidProperties {
                            blast_resistance: release_fluids::RESISTANCE,
                            tint_rgb: tint,
                            ..Default::default()
                        },
                        fall_distance_modifier: 0.0,
                        ..Default::default()
                    },
                    placement: None,
                },
            )?;
            items.crafting_remainder(registry, bucket, "minecraft:bucket")?;
            vaporize.register::<Self>(registry, bucket)?;
        }
        Ok(())
    }
}

impl VaporizeBucket for DragonsPlus {
    fn vaporize(world: World<'_>, pos: Pos) -> bool {
        fluid_world::require().is_ok_and(|fluids| fluids.water_evaporates(world, pos))
    }
}

moddedmc_api::export_mod!(DragonsPlus);
