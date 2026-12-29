use std::sync::atomic::{AtomicBool, Ordering};

use moddedmc_api::abi::{self, PlayerRef, Str};
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, content, entities,
    fluid_world::{
        self, NativeFluidDefinition, NativeFluidPlacementPlan, NativeFluidPlacementSource,
        NativeFluidProperties, NativeFluidPropertiesV2,
    },
    items::{self, Item},
    mob_ai, mobs,
    services::fluid_handlers,
};

const SOURCE: &str = "native_fluid_fixture:oil";
const FLOWING: &str = "native_fluid_fixture:flowing_oil";
const BUCKET: &str = "native_fluid_fixture:oil_bucket";
const BLOCK: &str = "native_fluid_fixture:oil_block";
const EXPERIENCE_SOURCE: &str = "native_fluid_fixture:experience";
const EXPERIENCE_FLOWING: &str = "native_fluid_fixture:flowing_experience";
const EXPERIENCE_BUCKET: &str = "native_fluid_fixture:experience_bucket";
const EXPERIENCE_BLOCK: &str = "native_fluid_fixture:experience_block";
static VAPORIZE_ENABLED: AtomicBool = AtomicBool::new(true);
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
const EXPERIENCE_PROPERTIES: NativeFluidPropertiesV2 = NativeFluidPropertiesV2 {
    base: NativeFluidProperties {
        viscosity: 1000,
        density: 1000,
        blast_resistance: 100.0,
        tint_rgb: 0x70d8ff,
        tick_delay: 5,
        level_decrease: 1,
        slope_find_distance: 4,
        source_conversion: false,
    },
    light_level: 15,
    fall_distance_modifier: 0.0,
    can_push_entity: false,
    can_swim: false,
    can_drown: false,
    experience_vaporize_on_placement: true,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?;
        mobs::require()?;
        mobs::require_native_fish_buckets()?;
        mobs::require_physics()?;
        mob_ai::require_steering()?;
        let ai = mob_ai::require()?;
        ai.require_extension(mob_ai::MobAiExtension::NavigatorSelection)?;
        ai.require_extension(mob_ai::MobAiExtension::RuntimeNavigator)?;
        ai.require_extension(mob_ai::MobAiExtension::NavigationQueries)?;
        entities::require()?.require_extension(entities::EntitiesExtension::Movement)?;
        fluid_world::require_native()?;
        fluid_world::require_placement()?;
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
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: EXPERIENCE_BUCKET,
                    display_name: "Experience Bucket",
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
        fluid_world::require_placement()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(
                reg,
                fluid_world::NativeFluidDefinitionV2 {
                    source: EXPERIENCE_SOURCE,
                    flowing: EXPERIENCE_FLOWING,
                    block: EXPERIENCE_BLOCK,
                    bucket: EXPERIENCE_BUCKET,
                    still_texture: "minecraft:block/water_still",
                    flow_texture: "minecraft:block/water_flow",
                    properties: EXPERIENCE_PROPERTIES,
                    placement: Some(experience_placement),
                },
            )?;
        register_fish(reg)?;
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
        )?;
        reg.add_command(
            "native_fluid_placement",
            "Check native fluid placement simulation and refusal cases",
            2,
        )?;
        reg.add_command(
            "native_fluid_disable_vaporize",
            "Disable experience fluid vaporization",
            3,
        )?;
        reg.add_command(
            "native_fluid_enable_vaporize",
            "Enable experience fluid vaporization",
            4,
        )?;
        reg.add_command(
            "native_fluid_commit",
            "Commit a simulated experience fluid vaporization",
            5,
        )?;
        reg.add_command(
            "native_fluid_api_place",
            "Place experience fluid through the direct API when vaporization is disabled",
            6,
        )?;
        reg.add_command("native_fluid_swim", "Check native swimming routes", 7)
    }

    fn command(&self, tag: u64, _command: Command<'_>) -> i32 {
        let passed = match tag {
            0 => identities().unwrap_or(false),
            1 => content::loaded_worlds::require()
                .ok()
                .and_then(|worlds| worlds.with_world("minecraft:overworld", cells))
                .flatten()
                .unwrap_or(false),
            2 => content::loaded_worlds::require()
                .ok()
                .and_then(|worlds| worlds.with_world("minecraft:overworld", placement_probe))
                .flatten()
                .unwrap_or(false),
            3 => {
                VAPORIZE_ENABLED.store(false, Ordering::Relaxed);
                true
            }
            4 => {
                VAPORIZE_ENABLED.store(true, Ordering::Relaxed);
                true
            }
            5 => content::loaded_worlds::require()
                .ok()
                .and_then(|worlds| worlds.with_world("minecraft:overworld", placement_commit_probe))
                .flatten()
                .unwrap_or(false),
            6 => content::loaded_worlds::require()
                .ok()
                .and_then(|worlds| worlds.with_world("minecraft:overworld", direct_api_place_probe))
                .flatten()
                .unwrap_or(false),
            7 => content::loaded_worlds::require()
                .ok()
                .and_then(|worlds| worlds.with_world("minecraft:overworld", swim_probe))
                .flatten()
                .unwrap_or(false),
            _ => false,
        };
        moddedmc_api::info(&format!("native_fluid probe={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn register_fish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    use RegistrationError::{DuplicateId, InvalidDefinition};
    const FISH: &str = "native_fluid_fixture:fish";
    const KEY: &str = "native_fluid_fixture:color";
    const FIRST: &str = "native_fluid_fixture:first_bucket";
    const SECOND: &str = "native_fluid_fixture:second_bucket";
    let items = items::require().map_err(|_| InvalidDefinition)?;
    for id in [FIRST, SECOND] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name: "Fish Bucket",
                carrier: "minecraft:tropical_fish_bucket",
                model: "minecraft:item/tropical_fish_bucket",
            },
        )?;
    }
    mobs::require().map_err(|_| InvalidDefinition)?.add_mob(
        reg,
        &mobs::Mob {
            id: FISH,
            carrier: "minecraft:cod",
            attributes: &[],
        },
    )?;
    mob_ai::require()
        .map_err(|_| InvalidDefinition)?
        .configure_navigator(reg, FISH, abi::MobNavigator::RegisteredFluidSwimmer)?;
    let steering = mob_ai::require_steering().map_err(|_| InvalidDefinition)?;
    let control = mob_ai::SmoothSwimming {
        max_turn_x: 85,
        max_turn_y: 10,
        water_speed: 0.75,
        land_speed: 0.5,
        apply_gravity: false,
    };
    if steering.smooth_swimming(
        reg,
        FISH,
        mob_ai::SmoothSwimming {
            water_speed: f32::NAN,
            ..control
        },
    ) != Err(InvalidDefinition)
    {
        return Err(InvalidDefinition);
    }
    steering.smooth_swimming(reg, FISH, control)?;
    if steering.smooth_swimming(reg, FISH, control) != Err(DuplicateId) {
        return Err(InvalidDefinition);
    }
    let buckets = mobs::require_native_fish_buckets().map_err(|_| InvalidDefinition)?;
    let pair = &[FIRST, SECOND];
    // A failed family binding must leave even its valid first member available for retry.
    if buckets.bind_variants(reg, pair, FISH, "minecraft:water_bucket", KEY)
        != Err(InvalidDefinition)
        || buckets.bind_variants(reg, pair, FISH, BUCKET, "other:color") != Err(InvalidDefinition)
        || buckets.bind_variants(reg, &[FIRST, FIRST], FISH, BUCKET, KEY) != Err(DuplicateId)
        || buckets.bind_variants(reg, &[FIRST, BUCKET], FISH, BUCKET, KEY) != Err(InvalidDefinition)
        || buckets.air_supply(reg, FISH, 0, 600) != Err(InvalidDefinition)
    {
        return Err(InvalidDefinition);
    }
    buckets.bind_variants(reg, pair, FISH, BUCKET, KEY)?;
    buckets.air_supply(reg, FISH, 500, 600)?;
    if buckets.air_supply(reg, FISH, 300, 300) != Err(DuplicateId) {
        return Err(InvalidDefinition);
    }
    Ok(())
}

fn swim_probe(world: content::World<'_>) -> Option<bool> {
    let entities = entities::require().ok()?;
    let ai = mob_ai::require().ok()?;
    let steering = mob_ai::require_steering().ok()?;
    let physics = mobs::require_physics().ok()?;
    let mobs = mobs::require().ok()?;
    for id in entities.entities_in(world, [1025., 199., 1025.], [1037., 201., 1026.], 0) {
        if let Some(Some(passed)) = entities.with_entity(world, id, |mob| {
            if mobs.kind(mob)? != "native_fluid_fixture:fish" {
                return None;
            }
            let allowed = |x| {
                ai.navigation_score(mob, Pos { x, y: 200, z: 1030 })
                    .map(|score| score.malus >= 0.)
            };
            let destination = [1035.5, 200., 1025.5];
            let registered = allowed(1026)?
                && !allowed(1029)?
                && !allowed(1032)?
                && ai.navigation_reaches(mob, destination, 0.)?;
            let ordinary = ai.set_navigator(mob, abi::MobNavigator::BreachingSwimmer)
                && !ai.navigation_reaches(mob, destination, 0.)?;
            let restored = ai.set_navigator(mob, abi::MobNavigator::RegisteredFluidSwimmer);
            Some(
                registered
                    && ordinary
                    && restored
                    && steering.set_speed(mob, 0.25)
                    && !steering.set_speed(mob, f32::NAN)
                    && !steering.set_speed(mob, -1.)
                    && physics.travel_state(mob)?.speed == 0.25
                    && steering.set_speed(mob, 0.),
            )
        }) {
            return Some(passed);
        }
    }
    None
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
    let placement = fluid_world::require_placement().ok()?;
    let legacy_v2 = placement.definition(FLOWING)?;
    let experience = placement.definition(EXPERIENCE_FLOWING)?;
    moddedmc_api::info(&format!("native_fluid source_id={source} flow_id={flow}"));
    // Since 26.4, vanilla flow is state data. Registered families still have two IDs.
    for (id, name) in [
        (0, "minecraft:empty"),
        (1, "minecraft:water"),
        (2, "minecraft:lava"),
    ] {
        if registry.registry_id(name) != Some(id)
            || registry.registry_name(id).as_deref() != Some(name)
        {
            return Some(false);
        }
    }
    for (id, name) in [
        (source, SOURCE),
        (flow, FLOWING),
        (registry.registry_id(EXPERIENCE_SOURCE)?, EXPERIENCE_SOURCE),
        (
            registry.registry_id(EXPERIENCE_FLOWING)?,
            EXPERIENCE_FLOWING,
        ),
    ] {
        if id < 3 || registry.registry_name(id).as_deref() != Some(name) {
            return Some(false);
        }
    }
    Some(
        source != flow
            && registry.registry_id("minecraft:flowing_water").is_none()
            && registry.registry_id("minecraft:flowing_lava").is_none()
            && registry
                .registry_id("native_fluid_fixture:missing")
                .is_none()
            && pair.source == SOURCE
            && pair.flowing == FLOWING
            && pair.bucket == BUCKET
            && definition.block == BLOCK
            && definition.still_texture == "minecraft:block/water_still"
            && definition.flow_texture == "minecraft:block/water_flow"
            && definition.properties == PROPERTIES
            && legacy_v2.properties
                == NativeFluidPropertiesV2 {
                    base: PROPERTIES,
                    fall_distance_modifier: 0.0,
                    ..NativeFluidPropertiesV2::default()
                }
            && experience.block == EXPERIENCE_BLOCK
            && experience.properties == EXPERIENCE_PROPERTIES,
    )
}

unsafe extern "C" fn experience_placement(
    _pos: Pos,
    _fluid: Str,
    amount: u32,
    source: u8,
    player: PlayerRef,
    out: *mut NativeFluidPlacementPlan,
) -> bool {
    let expects_player = source == abi::NATIVE_FLUID_SOURCE_PLAYER_BUCKET;
    if expects_player != !player.0.is_null() {
        return false;
    }
    // SAFETY: the host supplies a writable plan for this synchronous callback.
    let Some(out) = (unsafe { out.as_mut() }) else {
        return false;
    };
    if !VAPORIZE_ENABLED.load(Ordering::Relaxed) {
        *out = NativeFluidPlacementPlan::default();
    } else {
        *out = NativeFluidPlacementPlan {
            action: abi::NATIVE_FLUID_PLACE_HANDLED,
            accepted: if amount == 999 { amount - 1 } else { amount },
            experience: 1,
            sound: Str::from("minecraft:item.bottle.empty"),
            volume: 0.5,
            pitch: 1.0,
        };
    }
    true
}

fn placement_probe(world: content::World<'_>) -> Option<bool> {
    let placement = fluid_world::require_placement().ok()?;
    let fluid = fluid_world::require().ok()?;
    let pos = Pos { x: 6, y: 150, z: 0 };
    let same_fluid_pos = Pos {
        x: 12,
        y: 150,
        z: 0,
    };
    let before = fluid.inspect(world, pos)?;
    let simulated = placement.place(
        world,
        EXPERIENCE_SOURCE,
        pos,
        1000,
        NativeFluidPlacementSource::Api,
        true,
    )?;
    let after_simulation = fluid.inspect(world, pos)?;
    let partial = placement.place(
        world,
        EXPERIENCE_SOURCE,
        pos,
        999,
        NativeFluidPlacementSource::Api,
        true,
    )?;
    let invalid_player_source = placement.place(
        world,
        EXPERIENCE_SOURCE,
        pos,
        1000,
        NativeFluidPlacementSource::PlayerBucket,
        true,
    )?;
    let unloaded = placement.place(
        world,
        EXPERIENCE_SOURCE,
        Pos {
            x: 1024,
            y: 150,
            z: 1024,
        },
        1000,
        NativeFluidPlacementSource::Api,
        true,
    )?;
    let out_of_bounds = placement.place(
        world,
        EXPERIENCE_SOURCE,
        Pos { y: 400, ..pos },
        1000,
        NativeFluidPlacementSource::Api,
        true,
    )?;
    let same_fluid_before = fluid.inspect(world, same_fluid_pos)?;
    let same_fluid_attempt = placement.place(
        world,
        EXPERIENCE_SOURCE,
        same_fluid_pos,
        1000,
        NativeFluidPlacementSource::Api,
        false,
    )?;
    let same_fluid_after = fluid.inspect(world, same_fluid_pos)?;
    Some(
        before.fluid.is_none()
            && after_simulation.fluid.is_none()
            && simulated.status == fluid_world::NativeFluidPlacementStatus::Handled
            && simulated.amount == 1000
            && partial.status == fluid_world::NativeFluidPlacementStatus::Refused
            && partial.amount == 0
            && invalid_player_source.status == fluid_world::NativeFluidPlacementStatus::Refused
            && invalid_player_source.amount == 0
            && unloaded.status == fluid_world::NativeFluidPlacementStatus::Refused
            && out_of_bounds.status == fluid_world::NativeFluidPlacementStatus::Refused
            && same_fluid_before.fluid.is_some()
            && same_fluid_attempt.status == fluid_world::NativeFluidPlacementStatus::Refused
            && same_fluid_attempt.amount == 0
            && same_fluid_after.fluid.is_some(),
    )
}

fn placement_commit_probe(world: content::World<'_>) -> Option<bool> {
    let placement = fluid_world::require_placement().ok()?;
    let fluid = fluid_world::require().ok()?;
    let pos = Pos { x: 6, y: 150, z: 0 };
    let committed = placement.place(
        world,
        EXPERIENCE_SOURCE,
        pos,
        1000,
        NativeFluidPlacementSource::Api,
        false,
    )?;
    let after_commit = fluid.inspect(world, pos)?;
    Some(
        committed.status == fluid_world::NativeFluidPlacementStatus::Handled
            && committed.amount == 1000
            && after_commit.fluid.is_none(),
    )
}

fn direct_api_place_probe(world: content::World<'_>) -> Option<bool> {
    let placement = fluid_world::require_placement().ok()?;
    let fluid = fluid_world::require().ok()?;
    let pos = Pos { x: 8, y: 154, z: 0 };
    let placed = placement.place(
        world,
        EXPERIENCE_SOURCE,
        pos,
        1000,
        NativeFluidPlacementSource::Api,
        false,
    )?;
    let after = fluid.inspect(world, pos)?;
    Some(
        placed.status == fluid_world::NativeFluidPlacementStatus::Placed
            && placed.amount == 1000
            && after.fluid.as_deref() == Some(EXPERIENCE_SOURCE),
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
