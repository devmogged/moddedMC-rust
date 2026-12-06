//! Recruits 1.15.2 native server behavior on unmodified Java clients.
//! Pinned upstream models require custom clients. The native port registers
//! its twelve known entity types using safe vanilla carriers and its six
//! recruit worksite blocks using stock fletching-table models.
//!
//! Survival: place a worksite and interact with it while holding enough
//! emeralds near one eligible loaded vanilla villager. The native handler
//! converts that villager to a persistent owned recruit of the site's class.
//! Right-click a recruit to cycle orders; sneak-click cycles aggression.

pub mod ai;
mod ammo;
mod chunk_loading;
mod claim_commands;
mod claim_protection;
mod claims;
mod config;
mod eggs;
pub mod factions;
mod groups;
pub mod model;
mod noble;
mod orders;
mod patrols;
mod pillagers;
mod projectile_policy;
mod ranged;
mod routes;
pub mod shield;
mod special;
mod unit_counts;
pub mod units;
mod upkeep;
mod villages;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Branch, Commands, Node},
    content::{self, Block, BlockMaterial, Content, State, WorldExtension},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension},
    interaction::{self, Interaction, InteractionExtension},
    mob_ai::{self, MobAi, MobAiExtension},
    mobs::{self, Mob, MobHealth, Mobs, MobsExtension},
};

use model::CLASSES;

pub static MOBS: OnceLock<Mobs> = OnceLock::new();
