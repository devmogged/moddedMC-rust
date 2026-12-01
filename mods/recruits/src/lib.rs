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
pub mod model;
mod ranged;
pub mod units;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Commands, Node},
    content::{self, Block, BlockMaterial, Content, State, WorldExtension},
    entities::{self, Entities, EntitiesExtension},
    interaction::{self, Interaction, InteractionExtension},
    mob_ai::{self, MobAi, MobAiExtension},
    mobs::{self, Mob, MobHealth, Mobs, MobsExtension},
};

use model::CLASSES;

pub static MOBS: OnceLock<Mobs> = OnceLock::new();
pub static ENTITIES: OnceLock<Entities> = OnceLock::new();
pub static INTERACTION: OnceLock<Interaction> = OnceLock::new();
pub static CONTENT: OnceLock<Content> = OnceLock::new();
pub static MOB_AI: OnceLock<MobAi> = OnceLock::new();
pub static MOB_HEALTH: OnceLock<MobHealth> = OnceLock::new();
static COMMANDS: OnceLock<Commands> = OnceLock::new();

const ORDERS: [&str; 12] = [
    "status",
    "follow",
    "hold",
    "return",
    "wander",
    "protect",
    "work",
    "neutral",
    "aggressive",
    "raid",
    "passive",
    "holdhere",
];
const GROUP_TAG: u64 = 100;
const PROMOTE_TAG: u64 = 200;

pub struct Recruits;

impl Mod for Recruits {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::ControlledProjectiles)?;
        mobs.require_extension(MobsExtension::ControlledProjectileHit)?;
        mobs.require_extension(MobsExtension::CombatHistory)?;
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Carriers,
            EntitiesExtension::Player,
            EntitiesExtension::MobGeometry,
        ] {
            entities.require_extension(extension)?;
        }
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::MobUse)?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        let content = content::require()?;
        content.require_block_material()?;
        content.require_extension(WorldExtension::CollisionShape)?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::GameTime)?;
        let ai = mob_ai::require()?;
        ai.require_extension(MobAiExtension::Combat)?;
        let mob_health = mobs::require_health()?;
        mob_health.require_attributes()?;
        let commands = commands::require()?;
        units::initialize()?;

        let _ = MOBS.set(mobs);
        let _ = ENTITIES.set(entities);
        let _ = INTERACTION.set(interaction);
        let _ = CONTENT.set(content);
        let _ = MOB_AI.set(ai);
        let _ = MOB_HEALTH.set(mob_health);
        let _ = COMMANDS.set(commands);
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let (Some(&mobs), Some(&content), Some(&interaction), Some(&ai)) =
            (MOBS.get(), CONTENT.get(), INTERACTION.get(), MOB_AI.get())
        else {
            return Err(RegistrationError::InvalidDefinition);
        };
        ai.on_goal(ai::goal)?;
        for class in CLASSES {
            let profile = class.profile();
            mobs.add_mob(
                reg,
                &Mob {
                    id: profile.id,
                    carrier: profile.carrier,
                    attributes: &[
                        ("minecraft:max_health", profile.health),
                        ("minecraft:movement_speed", profile.speed),
                        ("minecraft:attack_damage", f64::from(profile.damage)),
                        ("minecraft:follow_range", profile.follow_range),
                    ],
                },
            )?;
            interaction.on_use_mob(reg, profile.id, units::used)?;
            ai.replace_goals(reg, profile.id)?;
            ai::register(ai, reg, profile.id)?;
            mobs.on_death(reg, profile.id, units::died)?;

            if let Some(worksite) = profile.worksite {
                content.add_block(
                    reg,
                    &Block {
                        id: worksite,
                        display_name: match class {
                            model::Class::Recruit => "Recruit Table",
                            model::Class::Shieldman => "Shieldman Table",
                            model::Class::Bowman => "Bowman Table",
                            model::Class::Crossbowman => "Crossbowman Table",
                            model::Class::Horseman => "Horseman Table",
                            model::Class::Nomad => "Nomad Table",
                            _ => "Recruits Table",
                        },
                        entity: "",
                        item_model: "minecraft:item/fletching_table",
                        states: &[State {
                            properties: "",
                            physical: "minecraft:fletching_table",
                            model: "minecraft:block/fletching_table",
                            rotating_model: "",
                            x: 0,
                            y: 0,
                            orientation: [0.0, 0.0, 0.0, 1.0],
                            shape: &[],
                        }],
                    },
                    None,
                )?;
                content.set_block_material(
                    reg,
                    worksite,
                    &BlockMaterial {
                        template: "minecraft:fletching_table",
                        hardness: Some(2.5),
                        map_color: None,
                    },
                )?;
            }
        }
        interaction.on_use_block(reg, units::used_worksite)?;
        content.on_tick(reg, ranged::tick)?;
        let commands = COMMANDS.get().ok_or(RegistrationError::InvalidDefinition)?;
        let mut nodes = Vec::new();
        for (index, name) in ORDERS.iter().enumerate() {
            nodes.push(Node {
                parent: None,
                name,
                argument: Argument::Literal,
                tag: Some(index as u64 + 1),
            });
        }
        let group = nodes.len() as u32;
        nodes.push(Node {
            parent: None,
            name: "group",
            argument: Argument::Literal,
            tag: None,
        });
        nodes.push(Node {
            parent: Some(group),
            name: "color",
            argument: Argument::String,
            tag: Some(GROUP_TAG),
        });
        for (index, name) in ORDERS.iter().enumerate() {
            nodes.push(Node {
                parent: Some(group + 1),
                name,
                argument: Argument::Literal,
                tag: Some(GROUP_TAG + index as u64 + 1),
            });
        }
        let promote = nodes.len() as u32;
        nodes.push(Node {
            parent: None,
            name: "promote",
            argument: Argument::Literal,
            tag: None,
        });
        for (index, name) in ["messenger", "scout", "patrol_leader"]
            .into_iter()
            .enumerate()
        {
            nodes.push(Node {
                parent: Some(promote),
                name,
                argument: Argument::Literal,
                tag: Some(PROMOTE_TAG + index as u64),
            });
        }
        commands.add(
            reg,
            "recruits",
            "Orders nearby owned Recruits through stock Java commands",
            0,
            &nodes,
        )?;
        Ok(())
    }

    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        if tag >= PROMOTE_TAG {
            return match tag - PROMOTE_TAG {
                0 => units::promote_command(command, model::Class::Messenger),
                1 => units::promote_command(command, model::Class::Scout),
                2 => units::promote_command(command, model::Class::PatrolLeader),
                _ => 0,
            };
        }
        let (index, color) = if tag >= GROUP_TAG {
            let Some(color) = COMMANDS
                .get()
                .and_then(|commands| commands.string(&command, "color"))
            else {
                return 0;
            };
            (tag.saturating_sub(GROUP_TAG + 1), Some(color))
        } else {
            (tag.saturating_sub(1), None)
        };
        let Some(requested) = ORDERS.get(index as usize) else {
            return 0;
        };
        units::command(command, requested, color.as_deref())
    }
}

moddedmc_api::export_mod!(Recruits);
