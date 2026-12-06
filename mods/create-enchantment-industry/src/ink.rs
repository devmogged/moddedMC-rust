//! Ink from Enchantment Industry 1.4.1.

use std::sync::OnceLock;

use fastnbt::nbt;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{ENTITY_LIVING, ENTITY_PLAYER},
    content::{Content, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, EntitiesExtension, Entity},
    fluid_world::{self, FluidGeometry, NativeFluidDefinition, NativeFluidProperties},
    items::{self, Item},
};

const INK: &str = "create_enchantment_industry:ink";
const FLOWING_INK: &str = "create_enchantment_industry:flowing_ink";
const BUCKET: &str = "create_enchantment_industry:ink_bucket";
const EYE_FLUID_OFFSET: f64 = 0.111_111_11_f32 as f64;
const EFFECT_INTERVAL: i32 = 20;
const BLINDNESS_TICKS: i32 = 100;

static GEOMETRY: OnceLock<FluidGeometry> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();

pub(crate) fn is_ink(fluid: &str) -> bool {
    matches!(fluid, INK | FLOWING_INK)
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    fluid_world::require_native()?;
    content.require_extension(WorldExtension::DescribeState)?;
    let _ = CONTENT.set(content);
    let effects = effects::require()?;
    effects.require_effect_flags()?;
    let _ = EFFECTS.set(effects);
    let _ = GEOMETRY.set(fluid_world::require_geometry()?);
    entities::require()?.require_extension(EntitiesExtension::MobGeometry)?;
    Ok(())
}

pub(crate) fn entity_inside(world: World<'_>, pos: Pos, state: u32, entity: Entity<'_>) {
    if !entity.age().is_some_and(|age| age % EFFECT_INTERVAL == 0) {
        return;
    }
    let Some(view) = entity.view() else { return };
    if view.kind & (ENTITY_LIVING | ENTITY_PLAYER) == 0 {
        return;
    }
    let Some(eye_height) = entity.eye_height() else {
        return;
    };
    let [x, y, z] = view.position;
    let eye_y = y + eye_height - EYE_FLUID_OFFSET;
    let eye = Pos {
        x: x.floor() as i32,
        y: eye_y.floor() as i32,
        z: z.floor() as i32,
    };
    if eye != pos {
        return;
    }
    // The world fluid ID query only names vanilla fluids. A registered ink
    // block holds both the source and flowing variants.
    if !CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|selector| selector.split('[').next() == Some(INK))
    {
        return;
    }
    let heights = GEOMETRY
        .get()
        .and_then(|geometry| geometry.heights(world, eye));
    if heights.is_some_and(|heights| eye_y < f64::from(eye.y) + f64::from(heights.height))
        && let Some(effects) = EFFECTS.get()
    {
        effects.add_effect_with_flags(
            entity,
            "minecraft:blindness",
            BLINDNESS_TICKS,
            0,
            true,
            false,
            false,
        );
    }
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let stack = fastnbt::to_bytes(&nbt!({
        "id": "minecraft:paper",
        "components": { "minecraft:max_stack_size": 1 },
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: BUCKET,
            display_name: "Ink Bucket",
            carrier: "minecraft:paper",
            model: "create_enchantment_industry:item/ink_bucket",
        },
        &stack,
    )?;
    let fluids = fluid_world::require_native().map_err(|_| RegistrationError::InvalidDefinition)?;
    fluids.register(
        registry,
        NativeFluidDefinition {
            source: INK,
            flowing: FLOWING_INK,
            block: INK,
            bucket: BUCKET,
            still_texture: "create_enchantment_industry:fluid/ink_still",
            flow_texture: "create_enchantment_industry:fluid/ink_flow",
            properties: NativeFluidProperties {
                viscosity: 1000,
                density: 1000,
                blast_resistance: 100.0,
                tint_rgb: 0xff_ffff,
                tick_delay: 25,
                level_decrease: 2,
                slope_find_distance: 4,
                source_conversion: false,
            },
        },
    )
}
