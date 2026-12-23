//! Track materials and railway building blocks from Steam 'n' Rails 1.7.3.
use std::{cell::RefCell, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, block_physics,
    content::{self, BlockMaterial, ContentEvent, World},
    interaction::{self, BlockUseResult, PlayerWillDestroy, UseBlock, UseOnBlock, UseResult},
    items::{self, Item},
    services::{
        create_doors, create_flywheels, create_ladders,
        create_tracks::{self, Gauge, StandardTrack, Tracks},
    },
};

mod animated_doors;
mod boilers;
mod caps;
mod carts;
mod casing;
mod compat_tracks;
mod conductor;
mod copycat;
mod crossing;
mod flywheels;
mod fuel;
mod handcar;
mod hardware;
mod hinged_doors;
mod ladders;
mod materials;
mod paint_fluid;
mod paint_projectile;
mod painting;
mod palettes;
mod radiator;
mod release_display_parts;
mod release_drink_timing;
mod release_factories;
mod release_hardware;
mod release_items;
mod schedule;
mod semaphores;
mod server_config;
mod smokestacks;
mod special_tracks;
mod switch_visuals;
mod track_hardware;
mod trapdoors;
mod vent;
mod vertical_connections;
mod whistle;

static TRACKS: OnceLock<Tracks> = OnceLock::new();

struct Railways;

impl Mod for Railways {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_block_material()?;
        content.require_glass_render()?;
        content.require_state_shapes()?;
        content.require_block_itemless()?;
        content.require_replaced()?;
        content.require_random_tick()?;
        moddedmc_api::block_displays::require()?;
        moddedmc_api::stacks::require_displays()?;
        moddedmc_api::player_transactions::require()?;
        moddedmc_api::block_output::require_positioned()?;
        content.require_neighbor_shape()?;
        content.require_sneak_use()?;
        for ext in [
            content::WorldExtension::DescribeState,
            content::WorldExtension::GameTime,
            content::WorldExtension::Destroy,
            content::WorldExtension::NeighborShapes,
            content::WorldExtension::FluidId,
            content::WorldExtension::Survival,
            content::WorldExtension::CompareTransition,
            content::WorldExtension::ContentEntityTransaction,
            content::WorldExtension::CompareState,
        ] {
            content.require_extension(ext)?;
        }
        block_physics::require()?.require_state_predicates()?;
        let interaction = interaction::require()?;
        interaction.require_extension(interaction::InteractionExtension::BlockUse)?;
        interaction.require_extension(interaction::InteractionExtension::ItemUse)?;
        interaction.require_extension(interaction::InteractionExtension::Exhaustion)?;
        interaction.require_extension(interaction::InteractionExtension::PlaceHeldBlock)?;
        interaction.require_extension(interaction::InteractionExtension::PlayerWillDestroy)?;
        moddedmc_api::entities::require()?
            .require_extension(moddedmc_api::entities::EntitiesExtension::CollisionBox)?;
        moddedmc_api::stacks::require()?
            .require_extension(moddedmc_api::stacks::StacksExtension::Match)?;
        moddedmc_api::effects::require()?.require_particle_options()?;
        items::require()?;
        items::require_defaults()?;
        let resources = moddedmc_api::resources::require()?;
        resources.require_pack_item_filter()?;
        resources.require_packaged_mod_presence()?;
        release_items::start()?;
        painting::start()?;
        smokestacks::start()?;
        fuel::start()?;
        moddedmc_api::multi_entity_cas::require_player()?;
        carts::start()?;
        casing::require()?;
        switch_visuals::start()?;
        conductor::start()?;
        let tracks = create_tracks::require()?;
        tracks.require_without_collision()?;
        tracks.require_mixed_crossing()?;
        tracks.require_gauges()?;
        tracks.require_bogey_sizes()?;
        tracks.require_signal_aspect()?;
        tracks.require_seated_controls()?;
        moddedmc_api::services::create_train_relocation::require()?;
        moddedmc_api::services::create_signal_displays::require()?;
        moddedmc_api::services::create_schedule_conditions::require_station()?;
        moddedmc_api::tags::require()?;
        let _ = TRACKS.set(tracks);
        let _ = ladders::SERVICE.set(create_ladders::require()?);
        let _ = animated_doors::SERVICE.set(create_doors::require()?);
        let _ = flywheels::SERVICE.set(create_flywheels::require()?);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let tracks = TRACKS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let unavailable = |_| RegistrationError::InvalidDefinition;
        let interaction = interaction::require().map_err(unavailable)?;
        interaction.on_use_on_block(registry, use_on_block)?;
        interaction.on_use_block(registry, use_block)?;
        interaction.on_player_will_destroy(registry, player_will_destroy)?;
        let content = content::require().map_err(unavailable)?;
        content.on_tick_with_external_nbt(registry, tick)?;
        content.on_replaced(registry, replaced)?;
        content.on_neighbor_shape(registry, smokestacks::neighbor_shape)?;
        let items = items::require().map_err(unavailable)?;
        caps::register(
            items,
            items::require_defaults().map_err(unavailable)?,
            registry,
        )?;
        release_items::register(
            registry,
            items,
            items::require_defaults().map_err(unavailable)?,
            interaction,
        )?;
        paint_fluid::publish(registry)?;
        paint_projectile::publish(registry)?;
        carts::register(registry)?;
        handcar::register(*tracks)?;
        schedule::register()?;
        if !moddedmc_api::services::create_train_relocation::require()
            .map_err(unavailable)?
            .configure_railways(server_config::CONFIG.unlimited_creative_relocation)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        conductor::register(registry, interaction)?;
        let physics = block_physics::require().map_err(unavailable)?;
        special_tracks::register(registry, content, physics, items, *tracks)?;
        track_hardware::register(registry, content, physics, *tracks)?;
        semaphores::register_signal_display(registry)?;
        palettes::register(content, physics, registry)?;
        flywheels::register(content, physics, registry)?;
        hardware::register(content, physics, items, registry)?;
        casing::register(content, registry, *tracks)?;
        smokestacks::register(registry)?;
        radiator::register()?;
        fuel::register()?;
        ladders::register(content, physics, registry)?;
        trapdoors::register(content, physics, registry)?;
        hinged_doors::register(content, physics, registry)?;
        boilers::register(content, physics, registry)?;
        animated_doors::register(content, physics, registry)?;
        tracks.register_mixed_crossing(
            registry,
            crossing::ID,
            "Generic Crossing",
            "railways:phantom",
            "railways:moddedmc/parts/crossing",
        )?;
        content.allow_sneak_use(registry, crossing::ID)?;
        set_track_properties(content, physics, registry, crossing::ID)?;
        for &(key, name) in materials::TRACKS {
            for (gauge, prefix, suffix) in [
                (Gauge::Standard, "", ""),
                (Gauge::Narrow, "Narrow ", "_narrow"),
                (Gauge::Wide, "Wide ", "_wide"),
            ] {
                if gauge == Gauge::Standard && key == "create_andesite" {
                    continue;
                }
                let material = format!("{key}{suffix}");
                let id = format!("railways:track_{material}");
                let intermediate = format!("track_incomplete_{material}");
                items.add_item(
                    registry,
                    &Item {
                        id: &format!("railways:{intermediate}"),
                        display_name: &format!("Incomplete {prefix}{name} Track"),
                        carrier: "minecraft:paper",
                        model: &format!("railways:item/{intermediate}"),
                    },
                )?;
                let track = StandardTrack {
                    id: &id,
                    name: &format!("{prefix}{name} Train Track"),
                    material: &format!("railways:{material}"),
                    model_prefix: &format!("railways:block/track/{material}/"),
                    item_model: &format!("railways:item/track_{material}"),
                };
                match (gauge, key) {
                    (Gauge::Standard, "tieless") => {
                        tracks.register_without_collision(registry, &track)?;
                    }
                    (Gauge::Standard, _) => tracks.register(registry, &track)?,
                    _ => tracks.register_gauged(registry, &track, gauge, key != "tieless")?,
                }
                set_track_properties(content, physics, registry, &id)?;
            }
        }
        compat_tracks::register(registry, *tracks, items, content, physics)?;
        Ok(())
    }
}

struct SuppressedDrop {
    dimension: String,
    position: Pos,
    tick: i64,
}

thread_local! {
    static SUPPRESSED_DROP: RefCell<Option<SuppressedDrop>> = const { RefCell::new(None) };
}

fn suppress_drop(world: World<'_>, position: Pos) {
    let suppression = world
        .dimension_id()
        .zip(world.game_time())
        .map(|(dimension, tick)| SuppressedDrop {
            dimension: dimension.to_owned(),
            position,
            tick,
        });
    SUPPRESSED_DROP.set(suppression);
}

fn suppressed(world: World<'_>, position: Pos) -> bool {
    SUPPRESSED_DROP.with_borrow_mut(|current| {
        if current.as_ref().is_some_and(|entry| {
            entry.position == position
                && world.dimension_id() == Some(entry.dimension.as_str())
                && world.game_time() == Some(entry.tick)
        }) {
            current.take();
            true
        } else {
            false
        }
    })
}

fn player_will_destroy(context: &PlayerWillDestroy<'_>) {
    crossing::player_will_destroy(context);
    copycat::player_will_destroy(context);
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    crossing::replaced(world, event);
    fuel::replaced(world, event);
    copycat::replaced(world, event);
}

fn set_track_properties(
    content: content::Content,
    physics: block_physics::BlockPhysics,
    registry: &mut Registry<'_>,
    id: &str,
) -> Result<(), RegistrationError> {
    content.set_block_material(
        registry,
        id,
        &BlockMaterial {
            template: "minecraft:stone",
            hardness: Some(0.8),
            map_color: Some("metal"),
        },
    )?;
    physics.set(registry, id, 0.8, 0.8, true, "minecraft:iron_block")
}

fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    // Only casing subscribes to external NBT edits. Preserve the existing
    // event contract for the other mechanics and the Create service.
    let casing_events = events;
    let ordinary;
    let events = if events
        .iter()
        .any(|event| event.reason == content::EXTERNAL_NBT_CHANGED)
    {
        ordinary = events
            .iter()
            .copied()
            .filter(|event| event.reason != content::EXTERNAL_NBT_CHANGED)
            .collect::<Vec<_>>();
        ordinary.as_slice()
    } else {
        events
    };
    boilers::tick(world, events);
    smokestacks::events(world, events);
    radiator::tick(world, events);
    fuel::events(world, time, events);
    semaphores::events(world, time, events);
    if let Some(doors) = animated_doors::SERVICE.get() {
        doors.events(world, time, events);
    }
    if let Some(flywheels) = flywheels::SERVICE.get() {
        flywheels.events(world, time, events);
    }
    vertical_connections::tick(world, events);
    casing::events(world, casing_events);
    copycat::events(world, events);
    if let Some(tracks) = TRACKS.get() {
        tracks.events(world, time, events);
    }
    switch_visuals::tick(world, events);
}

fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item == conductor::LENS {
        return if context.sneaking
            && context.player.is_some_and(|player| {
                conductor::clear_lens(context.world, player, &mut context.stack)
            }) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if context.item == handcar::ID {
        return match TRACKS.get().map(|tracks| tracks.use_item(context)) {
            Some(UseResult::Success) => UseResult::Success,
            _ => UseResult::Fail,
        };
    }
    match hardware::use_on_block(context) {
        UseResult::Pass => {}
        result => return result,
    }
    if let Some(result) = conductor::use_cap(context).or_else(|| carts::place(context)) {
        return result;
    }
    if let Some(flywheels) = flywheels::SERVICE.get() {
        let result = flywheels.apply_recipe(context);
        if result != UseResult::Pass {
            return result;
        }
    }
    TRACKS
        .get()
        .map_or(UseResult::Fail, |tracks| tracks.use_item(context))
}

fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    if let Some(result) = vent::use_block(context) {
        return result;
    }
    if let Some(result) = painting::use_brush(context).or_else(|| fuel::use_block(context)) {
        return result;
    }
    if let Some(result) = casing::use_block(context).or_else(|| copycat::use_block(context)) {
        return result;
    }
    if let Some(result) = smokestacks::use_block(context).or_else(|| semaphores::use_block(context))
    {
        return result;
    }
    if let Some(result) = track_hardware::use_switch(context) {
        return result;
    }
    match track_hardware::wrench(context) {
        BlockUseResult::Pass => {}
        result => return result,
    }
    if let Some(ladders) = ladders::SERVICE.get() {
        match ladders.use_block(context) {
            BlockUseResult::Pass => {}
            result => return result,
        }
    }
    match trapdoors::wrench(context) {
        BlockUseResult::Pass => {}
        result => return result,
    }
    match hinged_doors::use_block(context) {
        BlockUseResult::Pass => {}
        result => return result,
    }
    if let Some(result) = hardware::cycle_bogey(context) {
        return result;
    }
    match hardware::wrench(context) {
        BlockUseResult::Pass => {}
        result => return result,
    }
    boilers::use_block(context).unwrap_or_else(|| crossing::use_block(context))
}

moddedmc_api::export_mod!(Railways);
