//! Legendary Monsters 2.2.4 material port. Passive items are translated from ModItems.java
//! in the official 2026-10-23 NeoForge 1.21.1 release JAR.
//! Restricted assets stay in the user's local original JAR, never in this library.

use std::sync::OnceLock;
mod actors;
mod ancient_guardian;
mod annihilation_bottle;
mod arena;
mod blocks;
mod chorus_blade;
mod companions;
mod discs;
mod dune_bomb;
mod dune_sentinel;
mod eggs;
mod encounters;
mod endersent;
mod entity_catalog;
mod equipment;
mod flame_drifter;
mod flameborn_guard;
mod flameborn_warrior;
mod flavor;
mod fractured;
mod fractured_apostle;
mod frostbitten_golem;
mod haunted_guard;
mod haunted_knight;
mod hovering_hurricane;
mod knight_settings;
mod lava_eater;
mod mini_boss;
mod mossy_golem;
mod overgrown_colossus;
mod release_eggs;
mod release_entities;
mod release_settings;
mod release_spawns;
mod resurrected_knight;
mod sand_cannon;
mod shulker_mimic;
mod skeletosaurus;
mod skeletosaurus_egg;
mod skeloraptor;
mod somber_trapdoor;
mod stratling;
mod terrain_attacks;
mod throwable;
mod traps;
mod wandering_eye;
mod warped_fungussus;
mod warper;
mod wilds;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item, ItemDefaults, Items},
};

static ITEMS: OnceLock<Items> = OnceLock::new();
static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();
static CONTENT: OnceLock<moddedmc_api::content::Content> = OnceLock::new();
static WORLDGEN: OnceLock<moddedmc_api::worldgen_lookup::WorldgenLookup> = OnceLock::new();
static PHYSICS: OnceLock<moddedmc_api::block_physics::BlockPhysics> = OnceLock::new();
static MOBS: OnceLock<moddedmc_api::mobs::Mobs> = OnceLock::new();
static PRESENTATION: OnceLock<moddedmc_api::mobs::MobPresentation> = OnceLock::new();
static MOB_AI: OnceLock<moddedmc_api::mob_ai::MobAi> = OnceLock::new();
static ENTITIES: OnceLock<moddedmc_api::entities::Entities> = OnceLock::new();
static COMMANDS: OnceLock<moddedmc_api::commands::Commands> = OnceLock::new();
static INTERACTION: OnceLock<moddedmc_api::interaction::Interaction> = OnceLock::new();
static EFFECTS: OnceLock<moddedmc_api::effects::Effects> = OnceLock::new();

struct LegendaryMonsters;

// The released eye constructors keep default item properties. Eye of Air adds fire resistance.
const ENCOUNTER_EYES: &[(&str, &str)] = &[
    ("eye_of_air", "Eye of Air"),
    ("eye_of_annihilation", "Eye of Annihilation"),
    ("eye_of_bones", "Eye of Bones"),
    ("eye_of_chorus", "Eye of Chorus"),
    ("eye_of_frost", "Eye of Frost"),
    ("eye_of_ghost", "Eye of Ghost"),
    ("eye_of_magma", "Eye of Magma"),
    ("eye_of_many_ribs", "Eye of Many Ribs"),
    ("eye_of_moss", "Eye of Moss"),
    ("eye_of_sandstorm", "Eye of Sandstorm"),
    ("eye_of_shulker", "Eye of Shulker"),
    ("eye_of_soul", "Eye of Soul"),
];

// Pumpkin's generated EntityType::resource_name is a bare vanilla path.
// Accept the explicit vanilla namespace as well, without accepting other namespaces.
fn vanilla_type_path(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

/// Items registered as new Item(new Properties()), plus those with only fireResistant().
/// Netherite ingot carriers provide vanilla fire resistance; the other carriers are plain
/// stack-64 items.
const PASSIVE_MATERIALS: &[(&str, &str, &str)] = &[
    (
        "dinosaur_bone",
        "Dinosaur Bone",
        "minecraft:netherite_ingot",
    ),
    (
        "withered_bone",
        "Withered Bone",
        "minecraft:netherite_ingot",
    ),
    // LavaEatersSkinItem.java has only fireResistant() and no other behavior.
    (
        "lava_eaters_skin",
        "Lava Eater's Skin",
        "minecraft:netherite_ingot",
    ),
    (
        "chorus_crystal",
        "Chorus Crystal",
        "minecraft:amethyst_shard",
    ),
    ("frozen_rune", "Frozen Rune", "minecraft:amethyst_shard"),
    (
        "large_shulker_shell",
        "Large Shulker Shell",
        "minecraft:shulker_shell",
    ),
    (
        "nature_crystal",
        "Nature Crystal",
        "minecraft:amethyst_shard",
    ),
    ("void_gem", "Void Gem", "minecraft:amethyst_shard"),
    (
        "warped_mushroom_cap_part",
        "Warped Mushroom Cap Part",
        "minecraft:netherite_ingot",
    ),
    ("ancient_spike", "Ancient Spike", "minecraft:iron_ingot"),
    (
        "falling_cloud_projectile",
        "Falling Cloud Projectile",
        "minecraft:iron_ingot",
    ),
    (
        "falling_cloud_small_projectile",
        "Falling Cloud Small Projectile",
        "minecraft:iron_ingot",
    ),
    ("air_rune", "Air Rune", "minecraft:netherite_ingot"),
    (
        "knights_sword_blade_half",
        "Knight's Sword Blade Half",
        "minecraft:iron_ingot",
    ),
    ("long_stick_half", "Long Stick Half", "minecraft:stick"),
    (
        "deactivated_knight_summoner",
        "Deactivated Knight Summoner",
        "minecraft:iron_ingot",
    ),
    (
        "deactivated_guard_summoner",
        "Deactivated Guard Summoner",
        "minecraft:iron_ingot",
    ),
    (
        "primal_ice_shard",
        "Primal Ice Shard",
        "minecraft:amethyst_shard",
    ),
    (
        "withered_horn",
        "Withered Horn",
        "minecraft:netherite_ingot",
    ),
    (
        "chiseled_ancient_dripstone_shard",
        "Chiseled Ancient Dripstone Shard",
        "minecraft:iron_ingot",
    ),
    (
        "crystal_of_sandstorm",
        "Crystal of Sandstorm",
        "minecraft:amethyst_shard",
    ),
    ("cloud_rod", "Cloud Rod", "minecraft:stick"),
    (
        "enderitium_ingot",
        "Enderitium Ingot",
        "minecraft:iron_ingot",
    ),
    (
        "enderitium_gem",
        "Enderitium Gem",
        "minecraft:amethyst_shard",
    ),
    ("metal_debris", "Metal Debris", "minecraft:iron_ingot"),
    // MoltenMetalIngotItem.java only invokes Item(new Properties()).
    (
        "molten_metal_ingot",
        "Molten Metal Ingot",
        "minecraft:iron_ingot",
    ),
    // The source registers a plain WritableBookItem with default properties.
    ("guide_book", "Guide Book", "minecraft:writable_book"),
];

// Named-root ItemStack NBT: amethyst shard carrier with epic rarity.
// Both source items are plain Item instances with stack size 64.
const EPIC_DEFAULTS: &[u8] = b"\x0a\x00\x00\x08\x00\x02id\x00\x18minecraft:amethyst_shard\x0a\x00\x0acomponents\x08\x00\x10minecraft:rarity\x00\x04epic\x00\x00";
const EPIC_MATERIALS: &[(&str, &str, &str)] = &[
    ("portal_shard", "Portal Shard", "minecraft:amethyst_shard"),
    ("eye_crystal", "Eye Crystal", "minecraft:amethyst_shard"),
];

impl Mod for LegendaryMonsters {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let _ = ITEMS.set(items::require()?);
        let _ = DEFAULTS.set(items::require_defaults()?);
        equipment::start()?;
        let content = moddedmc_api::content::require()?;
        content.require_block_material()?;
        content.require_state_map_color()?;
        content.require_block_entityless()?;
        content.require_state_shapes()?;
        content.require_extension(moddedmc_api::content::WorldExtension::Dimension)?;
        content.require_extension(moddedmc_api::content::WorldExtension::GameTime)?;
        content.require_extension(moddedmc_api::content::WorldExtension::CollisionShape)?;
        content.require_extension(moddedmc_api::content::WorldExtension::FluidId)?;
        content.require_extension(moddedmc_api::content::WorldExtension::EntityBlockBreak)?;
        release_spawns::require(content)?;
        content.require_extension(moddedmc_api::content::WorldExtension::Random)?;
        let _ = WORLDGEN.set(moddedmc_api::worldgen_lookup::require()?);
        let _ = CONTENT.set(content);
        traps::require()?;
        let _ = PHYSICS.set(moddedmc_api::block_physics::require()?);
        let mobs = moddedmc_api::mobs::require()?;
        let _ = PRESENTATION.set(moddedmc_api::mobs::require_presentation()?);
        release_eggs::require()?;
        release_entities::require()?;
        mobs.require_extension(moddedmc_api::mobs::MobsExtension::Taming)?;
        mobs.require_extension(moddedmc_api::mobs::MobsExtension::AgeAndBreeding)?;
        mobs.require_extension(moddedmc_api::mobs::MobsExtension::DeathTicks)?;
        let _ = MOBS.set(mobs);
        let ai = moddedmc_api::mob_ai::require()?;
        moddedmc_api::mob_ai::require_target_veto()?;
        ai.require_extension(moddedmc_api::mob_ai::MobAiExtension::Combat)?;
        ai.require_extension(moddedmc_api::mob_ai::MobAiExtension::NavigationGoals)?;
        let _ = MOB_AI.set(ai);
        let entities = moddedmc_api::entities::require()?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::Carriers)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::Player)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::IncomingDamage)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::DamageAccepted)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::Players)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::Movement)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::PlayerInventory)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::CombatEffects)?;
        entities.require_extension(moddedmc_api::entities::EntitiesExtension::MobGeometry)?;
        let _ = ENTITIES.set(entities);
        let _ = COMMANDS.set(moddedmc_api::commands::require()?);
        let interaction = moddedmc_api::interaction::require()?;
        interaction.require_extension(moddedmc_api::interaction::InteractionExtension::BlockUse)?;
        interaction
            .require_extension(moddedmc_api::interaction::InteractionExtension::PreBlockUse)?;
        interaction.require_extension(moddedmc_api::interaction::InteractionExtension::MobUse)?;
        interaction
            .require_extension(moddedmc_api::interaction::InteractionExtension::PlayerPlaced)?;
        interaction.require_extension(
            moddedmc_api::interaction::InteractionExtension::PlayerWillDestroy,
        )?;
        interaction
            .require_extension(moddedmc_api::interaction::InteractionExtension::ImmediateItemUse)?;
        interaction
            .require_extension(moddedmc_api::interaction::InteractionExtension::ItemUseControl)?;
        let _ = INTERACTION.set(interaction);
        let effects = moddedmc_api::effects::require()?;
        effects.require_effect_flags()?;
        effects.require_custom_effects()?;
        effects.require_game_events()?;
        let _ = EFFECTS.set(effects);
        actors::require()?;
        dune_bomb::require()?;
        annihilation_bottle::require()?;
        sand_cannon::require()?;
        companions::require()?;
        skeletosaurus_egg::start()?;
        mini_boss::require()?;
        moddedmc_api::mobs::require_lifecycle()?;
        resurrected_knight::require()?;
        arena::require()?;
        ancient_guardian::require()?;
        endersent::require()?;
        lava_eater::require()?;
        frostbitten_golem::require()?;
        mossy_golem::require()?;
        shulker_mimic::require()?;
        skeletosaurus::require()?;
        hovering_hurricane::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        knight_settings::configure()?;
        let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for &(id, display_name, carrier) in PASSIVE_MATERIALS {
            items.add_item(
                registry,
                &Item {
                    id: &format!("legendary_monsters:{id}"),
                    display_name,
                    carrier,
                    model: &format!("legendary_monsters:item/{id}"),
                },
            )?;
        }
        let defaults = DEFAULTS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for &(id, name) in ENCOUNTER_EYES {
            let components = if id == "eye_of_air" {
                equipment::compound([("minecraft:damage_resistant", equipment::fire_resistance())])
            } else {
                equipment::compound([])
            };
            equipment::register_item(
                *defaults,
                registry,
                id,
                name,
                "minecraft:amethyst_shard",
                components,
            )?;
        }
        flavor::register(*defaults, registry)?;
        annihilation_bottle::register(*defaults, registry)?;
        wilds::register_effects(registry)?;
        wilds::register_food(*defaults, registry)?;
        for &(id, display_name, carrier) in EPIC_MATERIALS {
            defaults.add_item(
                registry,
                &Item {
                    id: &format!("legendary_monsters:{id}"),
                    display_name,
                    carrier,
                    model: &format!("legendary_monsters:item/{id}"),
                },
                EPIC_DEFAULTS,
            )?;
        }
        equipment::register(*defaults, registry)?;
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_tick(registry, |world, tick, events| {
                equipment::tick(world, tick, events);
                somber_trapdoor::tick(world, tick, events);
                traps::tick(world, tick, events);
            })?;
        chorus_blade::register(*defaults, registry)?;
        warper::register(*defaults, registry)?;
        discs::register(*defaults, registry)?;
        eggs::register(
            *items,
            *INTERACTION
                .get()
                .ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        blocks::register(
            *CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?,
            *PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        somber_trapdoor::register(registry)?;
        traps::register(registry)?;
        let interaction = INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        interaction.on_player_placed(registry, somber_trapdoor::placed)?;
        interaction.on_player_will_destroy(registry, somber_trapdoor::destroy)?;
        interaction.on_use_block(registry, somber_trapdoor::use_block)?;
        interaction.on_item_use_control(registry, |context, elapsed| match context.item {
            annihilation_bottle::ID => annihilation_bottle::use_control(context),
            _ => sand_cannon::use_control(context, elapsed),
        })?;
        actors::register(registry)?;
        annihilation_bottle::register_projectile(registry)?;
        entity_catalog::register(registry)?;
        encounters::register(registry)?;
        companions::register(registry)?;
        release_eggs::bind(registry)?;
        skeletosaurus_egg::register(registry)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_use_item(registry, |context| match context.item {
                chorus_blade::ID => chorus_blade::on_use(context),
                warper::ID => warper::on_use(context),
                _ => moddedmc_api::interaction::UseResult::Pass,
            })?;
        Ok(())
    }

    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        encounters::command(tag, command)
    }
}

// The .mmc mod id follows the crate; content retains the original namespace.
moddedmc_api::export_mod!(LegendaryMonsters);
