//! Recruits 1.15.2 native server behavior on unmodified Java clients.
//! Pinned upstream models require custom clients. The native port registers
//! its twelve known entity types using safe vanilla carriers and its six
//! recruit worksite blocks using stock fletching-table models.
//!
//! Survival: place a worksite and interact with it while holding enough
//! emeralds near one eligible loaded vanilla villager. The native handler
//! converts that villager to a persistent owned recruit of the site's class.
//! Right-click a recruit to cycle orders; sneak-click cycles aggression.

mod ai;
mod ammo;
mod captain;
mod chunk_loading;
mod claim_commands;
mod claim_protection;
mod claims;
mod config;
mod editor;
mod eggs;
mod factions;
mod groups;
mod inventory;
mod maintenance;
mod model;
mod noble;
mod orders;
mod patrols;
mod pillagers;
mod projectile_policy;
mod ranged;
mod routes;
mod shield;
mod siege;
mod special;
mod tactics;
mod unit_counts;
mod units;
mod upkeep;
mod villages;
mod water_route;
mod world_map;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Branch, Commands, Node},
    content::{self, Block, BlockMaterial, Content, State, WorldExtension},
    effects::{self, Effects, MobSoundProfile},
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
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static COMMANDS: OnceLock<Commands> = OnceLock::new();

const ORDERS: [&str; 25] = [
    "status",
    "follow",
    "hold",
    "return",
    "wander",
    "protect",
    "face",
    "work",
    "neutral",
    "aggressive",
    "raid",
    "passive",
    "hold-here",
    "forward",
    "backward",
    "move",
    "ungroup",
    "assign",
    "disband",
    "shields-up",
    "shields-down",
    "disband-keep-team",
    "clear-target",
    "rest",
    "stop-rest",
];
const GROUP_TAG: u64 = 100;
const TRANSFER_TAG: u64 = 900;
const FORMATION_TAG: u64 = 1000;
const GROUP_FORMATION_TAG: u64 = 1100;
const FORMATION_MODES: [(&str, &str, units::FormationMode); 7] = [
    ("formation", "formation-tight", units::FormationMode::Player),
    (
        "formation-follow",
        "formation-follow-tight",
        units::FormationMode::Follow,
    ),
    (
        "formation-hold",
        "formation-hold-tight",
        units::FormationMode::Hold,
    ),
    (
        "formation-face",
        "formation-face-tight",
        units::FormationMode::Face,
    ),
    (
        "formation-forward",
        "formation-forward-tight",
        units::FormationMode::Forward,
    ),
    (
        "formation-backward",
        "formation-backward-tight",
        units::FormationMode::Backward,
    ),
    (
        "formation-move",
        "formation-move-tight",
        units::FormationMode::Move,
    ),
];
pub struct Recruits;

mod trades;

impl Mod for Recruits {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        config::load();
        chunk_loading::initialize()?;
        if config::profession_block_trades() {
            moddedmc_api::villager_trades::require()?;
        }
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        mobs.require_extension(MobsExtension::ControlledProjectiles)?;
        mobs.require_extension(MobsExtension::ControlledProjectileHit)?;
        mobs.require_extension(MobsExtension::JournaledState)?;
        if !config::pillager_friendly_fire() {
            mobs.require_extension(MobsExtension::ProjectileImpacts)?;
            mobs.require_extension(MobsExtension::PetsSeats)?;
        }
        mobs.require_extension(MobsExtension::BedSleep)?;
        mobs.require_extension(MobsExtension::RaidEnvironment)?;
        mobs.require_extension(MobsExtension::VillagerBrain)?;
        mobs.require_extension(MobsExtension::SpawnContext)?;
        let entities = entities::require()?;
        if config::arrow_cleaning() {
            entities.require_extension(EntitiesExtension::GroundedArrowCleanup)?;
        }
        if config::no_damage_immunity() {
            entities.require_extension(EntitiesExtension::HurtCooldown)?;
        }
        if !config::pillager_friendly_fire() {
            entities.require_extension(EntitiesExtension::Projectiles)?;
        }
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Data,
            EntitiesExtension::Carriers,
            EntitiesExtension::Player,
            EntitiesExtension::Players,
            EntitiesExtension::MobGeometry,
            EntitiesExtension::Damage,
            EntitiesExtension::DamageAccepted,
            EntitiesExtension::EntityEvents,
            EntitiesExtension::DisplayName,
            EntitiesExtension::VillagerPoiRelease,
            EntitiesExtension::MountedTeleport,
        ] {
            entities.require_extension(extension)?;
        }
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::MobUse)?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::PreLivingUse)?;
        let content = content::require()?;
        content.require_block_material()?;
        content.require_extension(WorldExtension::CollisionShape)?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::MobWorldQueries)?;
        content.require_extension(WorldExtension::Raycast)?;
        content.require_extension(WorldExtension::OutlineWithFluids)?;
        content.require_extension(WorldExtension::Surface)?;
        content.require_extension(WorldExtension::Random)?;
        content.require_extension(WorldExtension::FluidId)?;
        content.require_extension(WorldExtension::LocalRain)?;
        content.require_extension(WorldExtension::Survival)?;
        let ai = mob_ai::require()?;
        ai.require_request_jump()?;
        ai.require_pack_animal()?;
        if let Ok(api) = mob_ai::ordered_bed_rest() {
            let _ = noble::ORDERED_REST.set(api);
        }
        patrols::init_pack_protection();
        ai.require_extension(MobAiExtension::Combat)?;
        ai.require_extension(MobAiExtension::DamageSource)?;
        ai.require_extension(MobAiExtension::MountedMobControl)?;
        ai.require_extension(MobAiExtension::NavigationGoals)?;
        ai.require_extension(MobAiExtension::NavigationQueries)?;
        ai.require_extension(MobAiExtension::BoundedRoutes)?;
        pillagers::initialize(ai)?;
        let mob_health = mobs::require_health()?;
        mob_health.require_attributes()?;
        let effects = effects::require()?;
        effects.require_effect_flags()?;
        effects.require_pvp()?;
        let commands = commands::require()?;
        commands.require_selectors()?;
        commands.require_tree()?;
        units::initialize()?;
        inventory::initialize()?;
        unit_counts::initialize()?;
        shield::initialize()?;
        ammo::initialize()?;
        ranged::initialize()?;
        moddedmc_api::world_points::require()?;
        factions::initialize()?;
        groups::initialize()?;
        routes::initialize()?;
        upkeep::initialize()?;
        villages::initialize()?;
        claim_commands::initialize()?;
        claim_protection::initialize(interaction, content)?;

        let _ = MOBS.set(mobs);
        let _ = ENTITIES.set(entities);
        let _ = INTERACTION.set(interaction);
        let _ = CONTENT.set(content);
        let _ = MOB_AI.set(ai);
        let _ = MOB_HEALTH.set(mob_health);
        let _ = EFFECTS.set(effects);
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
        eggs::register(reg, interaction)?;
        pillagers::register(ai, reg)?;
        patrols::register_caravan_ai(ai, reg)?;
        if config::no_damage_immunity() {
            ENTITIES
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .on_hurt_cooldown(reg, |_, _, id| config::reset_damage_cooldown(id))?;
        }
        if !config::pillager_friendly_fire() {
            mobs.on_projectile_impact(reg, projectile_policy::impact)?;
        }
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
                        // Java requests the attack-speed registry default but sets range explicitly.
                        ("minecraft:attack_speed", 4.0),
                        ("minecraft:entity_interaction_range", 0.0),
                        ("minecraft:follow_range", profile.follow_range),
                        (
                            "minecraft:knockback_resistance",
                            class.base_knockback_resistance(),
                        ),
                    ],
                },
            )?;
            if let Some(effects) = EFFECTS.get()
                && effects.require_mob_sound_profile().is_ok()
            {
                effects.mob_sound_profile(
                    reg,
                    profile.id,
                    &MobSoundProfile {
                        ambient: Some(""),
                        hurt: Some("minecraft:entity.villager.hurt"),
                        death: Some("minecraft:entity.villager.death"),
                        step: None,
                        blocking_hurt: Some("minecraft:item.shield.block"),
                        voice_volume: 0.4,
                    },
                )?;
            }
            interaction.on_use_mob(reg, profile.id, units::used)?;
            ENTITIES
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?
                .on_damage_accepted(reg, profile.id, units::wear_armor)?;
            if class != model::Class::Noble
                && let Some(rest) = noble::ORDERED_REST.get()
            {
                rest.register::<noble::RecruitOrderedRest>(reg, profile.id)?;
            }
            ai.replace_goals(reg, profile.id)?;
            ai::register(ai, reg, profile.id)?;
            ai.on_hurt(reg, profile.id, shield::hurt)?;
            shield::register(reg, profile.id)?;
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
                        item_model: "minecraft:block/fletching_table",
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
        trades::register(reg)?;
        interaction.on_use_block(reg, units::used_worksite)?;
        claim_protection::register(interaction, reg)?;
        ai.on_hurt(reg, "minecraft:player", shield::hurt)?;
        interaction.on_pre_use_living(reg, patrols::before_living_use)?;
        content.on_tick(reg, |world, time, events| {
            siege::tick_supplies(world);
            captain::tick_fire(world);
            maintenance::tick(world);
            chunk_loading::sweep(moddedmc_api::tick_count());
            world_map::tick(world);
            if config::arrow_cleaning()
                && moddedmc_api::tick_count().is_multiple_of(100)
                && let Some(entities) = ENTITIES.get()
            {
                let _ = entities.clean_grounded_arrows(world, 300);
            }
            ranged::tick(world, time, events);
            patrols::tick(world, time, events);
            claim_commands::tick(world, time);
            villages::tick(world);
            pillagers::tick(world);
            factions::tick_team_options(world, time);
        })?;
        let commands = COMMANDS.get().ok_or(RegistrationError::InvalidDefinition)?;
        factions::register(reg, *commands)?;
        unit_counts::register(reg)?;
        claim_commands::register(reg, *commands)?;
        world_map::register(reg, *commands)?;
        let mut nodes = Vec::new();
        for (index, name) in ORDERS.iter().enumerate() {
            if matches!(
                *name,
                "ungroup" | "assign" | "disband" | "disband-keep-team"
            ) {
                continue;
            }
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
        for (parent, base) in [
            (None, FORMATION_TAG),
            (Some(group + 1), GROUP_FORMATION_TAG),
        ] {
            for (index, (normal, tight, _)) in FORMATION_MODES.into_iter().enumerate() {
                for (offset, literal) in [normal, tight].into_iter().enumerate() {
                    let formation = nodes.len() as u32;
                    nodes.push(Node {
                        parent,
                        name: literal,
                        argument: Argument::Literal,
                        tag: None,
                    });
                    nodes.push(Node {
                        parent: Some(formation),
                        name: "layout",
                        argument: Argument::Word,
                        tag: Some(base + (2 * index + offset) as u64),
                    });
                }
            }
        }
        let transfer = nodes.len() as u32;
        nodes.extend([
            Node {
                parent: None,
                name: "transfer",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(transfer),
                name: "recruit",
                argument: Argument::Entity,
                tag: None,
            },
            Node {
                parent: Some(transfer + 1),
                name: "recipient",
                argument: Argument::Player,
                tag: Some(TRANSFER_TAG),
            },
        ]);
        for (name, start, stop) in [
            ("scout", special::SCOUT_START, special::SCOUT_STOP),
            ("messenger", special::SEND, special::CANCEL),
        ] {
            let root = nodes.len() as u32;
            nodes.extend([
                Node {
                    parent: None,
                    name,
                    argument: Argument::Literal,
                    tag: None,
                },
                Node {
                    parent: Some(root),
                    name: "recruit",
                    argument: Argument::Entity,
                    tag: None,
                },
                Node {
                    parent: Some(root + 1),
                    name: if name == "scout" { "start" } else { "send" },
                    argument: Argument::Literal,
                    tag: (name == "scout").then_some(start),
                },
                Node {
                    parent: Some(root + 1),
                    name: if name == "scout" { "stop" } else { "cancel" },
                    argument: Argument::Literal,
                    tag: Some(stop),
                },
            ]);
            if name == "messenger" {
                nodes.extend([
                    Node {
                        parent: Some(root + 2),
                        name: "recipient",
                        argument: Argument::Player,
                        tag: None,
                    },
                    Node {
                        parent: Some(root + 4),
                        name: "message",
                        argument: Argument::String,
                        tag: Some(start),
                    },
                    Node {
                        parent: Some(root + 1),
                        name: "treaty",
                        argument: Argument::Literal,
                        tag: None,
                    },
                    Node {
                        parent: Some(root + 6),
                        name: "recipient",
                        argument: Argument::Player,
                        tag: None,
                    },
                    Node {
                        parent: Some(root + 7),
                        name: "hours",
                        argument: Argument::Integer { min: 1, max: 8760 },
                        tag: Some(special::SEND_TREATY),
                    },
                ]);
            }
        }
        let root = nodes.len() as u32;
        nodes.extend([
            Node {
                parent: None,
                name: "noble",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(root),
                name: "recruit",
                argument: Argument::Entity,
                tag: Some(noble::OFFERS),
            },
            Node {
                parent: Some(root + 1),
                name: "select",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(root + 2),
                name: "class",
                argument: Argument::String,
                tag: Some(noble::SELECT),
            },
            Node {
                parent: Some(root + 3),
                name: "color",
                argument: Argument::String,
                tag: Some(noble::SELECT_GROUP),
            },
        ]);
        inventory::register(reg, &mut nodes)?;
        routes::register(reg, &mut nodes)?;
        groups::register(reg, &mut nodes)?;
        orders::register(&mut nodes, group + 1);
        upkeep::register(&mut nodes, group + 1);
        let admin_start = nodes.len();
        patrols::register_commands(&mut nodes);
        let admin = nodes.len() as u32;
        nodes.push(Node {
            parent: None,
            name: "admin",
            argument: Argument::Literal,
            tag: None,
        });
        noble::register_admin(&mut nodes, admin);
        factions::register_admin(&mut nodes, admin);
        claim_commands::register_admin(&mut nodes, admin);
        unit_counts::register_admin(&mut nodes, admin);
        eggs::register_admin(&mut nodes, admin);
        let teleport = nodes.len() as u32;
        nodes.extend([
            Node {
                parent: Some(admin),
                name: "tpRecruitsToOwner",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(teleport),
                name: "Owner",
                argument: Argument::Players,
                tag: Some(units::ADMIN_TELEPORT),
            },
        ]);
        let branches: Vec<_> = nodes
            .into_iter()
            .enumerate()
            .map(|(index, node)| Branch {
                node,
                op_level: if index >= admin_start { 2 } else { 0 },
            })
            .collect();
        commands.add_tree(
            reg,
            "recruits",
            "Orders nearby owned Recruits through stock Java commands",
            0,
            None,
            &branches,
        )?;
        Ok(())
    }

    fn menu_click(&self, player: moddedmc_api::Player<'_>, action: &str) {
        if action.starts_with("recruits:offer/") {
            noble::menu_click(player, action);
        } else {
            factions::menu_click(&player, action);
        }
        routes::map_click(&player, action);
        routes::library_click(&player, action);
        routes::army_click(&player, action);
        groups::menu_click(&player, action);
        special::answer_click(&player, action);
    }

    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        if tag == eggs::ADMIN_SPAWN {
            return COMMANDS
                .get()
                .map_or(0, |commands| eggs::command(command, *commands));
        }
        if tag == eggs::ADMIN_WRITE {
            return COMMANDS
                .get()
                .map_or(0, |commands| eggs::write_command(command, *commands));
        }
        if matches!(tag, unit_counts::ADMIN_GET | unit_counts::ADMIN_SET) {
            return COMMANDS.get().map_or(0, |commands| {
                unit_counts::admin_command(tag, command, *commands)
            });
        }
        if tag == inventory::COMMAND {
            return COMMANDS
                .get()
                .map_or(0, |commands| inventory::command(command, *commands));
        }
        if tag == units::ADMIN_TELEPORT {
            return COMMANDS
                .get()
                .map_or(0, |commands| units::admin_teleport(command, *commands));
        }
        if tag == world_map::TELEPORT {
            return COMMANDS
                .get()
                .map_or(0, |commands| world_map::teleport(command, *commands));
        }
        if factions::handles_admin(tag) {
            return COMMANDS.get().map_or(0, |commands| {
                factions::admin_command(tag, command, *commands)
            });
        }
        if noble::handles_admin(tag) {
            return COMMANDS
                .get()
                .map_or(0, |commands| noble::admin_command(tag, command, *commands));
        }
        if upkeep::handles(tag) {
            return COMMANDS
                .get()
                .map_or(0, |commands| upkeep::command(tag, command, *commands));
        }
        if patrols::handles(tag) {
            return patrols::command(tag, command);
        }
        if orders::handles(tag) {
            return COMMANDS
                .get()
                .map_or(0, |commands| orders::command(tag, command, *commands));
        }
        if groups::handles(tag) {
            return COMMANDS
                .get()
                .map_or(0, |commands| groups::command(tag, command, *commands));
        }
        if routes::handles(tag) {
            return COMMANDS
                .get()
                .map_or(0, |commands| routes::command(tag, command, *commands));
        }
        if factions::handles(tag) {
            return COMMANDS
                .get()
                .map_or(0, |commands| factions::command(tag, command, *commands));
        }
        if tag >= claim_commands::FIRST_TAG {
            return claim_commands::command(tag, command);
        }
        if tag == TRANSFER_TAG {
            return COMMANDS
                .get()
                .map_or(0, |commands| units::transfer(command, *commands));
        }
        if matches!(
            tag,
            special::SCOUT_START
                | special::SCOUT_STOP
                | special::SEND
                | special::CANCEL
                | special::SEND_TREATY
        ) {
            return COMMANDS
                .get()
                .map_or(0, |commands| special::command(tag, command, *commands));
        }
        if matches!(tag, noble::OFFERS | noble::SELECT | noble::SELECT_GROUP) {
            return COMMANDS
                .get()
                .map_or(0, |commands| noble::command(tag, command, *commands));
        }
        if tag >= FORMATION_TAG {
            let (index, color) = if tag >= GROUP_FORMATION_TAG {
                let Some(color) = COMMANDS
                    .get()
                    .and_then(|commands| commands.string(&command, "color"))
                else {
                    return 0;
                };
                (tag - GROUP_FORMATION_TAG, Some(color))
            } else {
                (tag - FORMATION_TAG, None)
            };
            let Some((_, _, mode)) = FORMATION_MODES.get((index / 2) as usize) else {
                return 0;
            };
            let Some(name) = COMMANDS
                .get()
                .and_then(|commands| commands.string(&command, "layout"))
            else {
                return 0;
            };
            return units::formation_command(
                command,
                &name,
                color.as_deref(),
                index % 2 != 0,
                *mode,
            );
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
