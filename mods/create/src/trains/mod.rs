//! Create train tracks, graph geometry and persisted global railway state.
mod bezier;
pub(super) mod bogey;
mod buffer;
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
mod item;
mod math;
pub(crate) mod observer;
mod operator_schedules;
mod placement;
pub(crate) mod portable;
mod propagate;
mod railway;
mod reconcile;
pub(crate) mod relocation;
mod runtime;
mod save;
pub(super) mod schedule;
pub(crate) mod schedule_conditions;
pub(crate) mod schedule_mail;
mod sections;
pub(crate) mod signal;
pub(crate) mod station;
mod switches;
mod targeting;
mod track;
mod track_outline;
pub(super) mod track_service;
pub(crate) mod train_names;
mod travelling_point;
mod visual;
mod world_graph;

pub(crate) use driving::TrainRuntime;
pub(crate) use item::use_on_block;
pub(crate) use railway::{
    RailUpdates, rebuild_at, register as register_saved, require as require_saved, summary,
};
pub(super) use runtime::{describe_state, placed_state, register};
