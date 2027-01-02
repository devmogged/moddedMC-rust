//! Create train tracks, graph geometry and persisted global railway state.
mod bezier;
pub(super) mod bogey;
mod bogey_visuals;
mod buffer;
mod build_limits;
mod cab_instruments;
mod carriage;
pub(super) mod controls;
mod couplers;
mod crossing;
mod curve;
mod curve_target;
pub(crate) mod display_data;
mod driving;
mod fuel;
mod graph;
mod handcar_collision;
mod impact;
mod item;
mod manual_station;
mod math;
pub(crate) mod observer;
mod operator_schedules;
mod placement;
pub(crate) mod platform_timetable;
pub(crate) mod portable;
mod propagate;
mod railway;
mod reconcile;
pub(crate) mod relocation;
mod runtime;
mod save;
pub(super) mod schedule;
mod schedule_cargo;
pub(crate) mod schedule_conditions;
mod schedule_groups;
mod schedule_instructions;
pub(crate) mod schedule_mail;
mod schedule_motion;
mod schedule_route;
pub(crate) mod schedule_signal;
mod schedule_wait;
mod sections;
pub(crate) mod signal;
mod signal_intersections;
pub(crate) mod station;
mod switches;
mod targeting;
mod track;
mod track_outline;
pub(super) mod track_service;
pub(crate) mod train_names;
mod train_status;
mod travelling_point;
mod visual;
mod world_graph;

pub(super) use cab_instruments::register as register_cab_instruments;
pub(crate) use driving::TrainRuntime;
pub(crate) use item::use_on_block;
pub(crate) use railway::{
    RailUpdates, rebuild_at, register as register_saved, require as require_saved, summary,
};
pub(super) use runtime::{describe_state, placed_state, register};

pub(crate) fn pre_use_cab_ray(context: &moddedmc_api::interaction::PreUseRay<'_>) -> bool {
    let mode = driving::game_mode(context.player);
    context.main_hand
        && !context.sneaking
        && context.may_build
        && matches!(mode, Some(0 | 1))
        && (context.stack_nbt.is_empty()
            || (mode == Some(0)
                && context
                    .player
                    .player_selected_slot()
                    .and_then(|slot| context.player.player_inventory_item(slot))
                    .as_deref()
                    == Some(schedule::ID)))
        && crate::with_world(context.world, |kinetics| {
            kinetics.train_runtime.use_cab_ray(context)
        })
}

pub(crate) fn use_conductor(
    ctx: &mut moddedmc_api::interaction::UseMob<'_>,
) -> moddedmc_api::interaction::UseResult {
    use moddedmc_api::interaction::UseResult;
    let (Some(player), Some(rider)) = (ctx.player, ctx.mob) else {
        return UseResult::Pass;
    };
    if !ctx.main_hand || driving::game_mode(player) == Some(3) || !driving::live_nonplayer(rider) {
        return UseResult::Pass;
    }
    let Some(carrier) = rider.vehicle().filter(|&carrier| {
        crate::ENTITIES.get().and_then(|entities| {
            entities.with_entity(ctx.world, carrier, crate::seat::is_train_carrier)
        }) == Some(true)
    }) else {
        return UseResult::Pass;
    };
    match crate::with_world(ctx.world, |kinetics| {
        kinetics
            .train_runtime
            .resume_from_conductor(ctx.world, carrier)
    }) {
        Some(true) => {
            driving::message(player, "Train Schedule resumed");
            UseResult::Success
        }
        Some(false) => {
            driving::message(
                player,
                "Release the train controls before resuming the schedule",
            );
            UseResult::Fail
        }
        None => UseResult::Pass,
    }
}
