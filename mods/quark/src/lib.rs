//! Native port of Quark 4.1-490.
//!
//! The original block and item models remain in the local Quark jar. The data files under
//! `resources/data` are copied from that release; the
//! bonded-leather recipe uses the vanilla leather item.

use std::sync::OnceLock;

mod abacus;
mod actors;
mod ambient_discs;
mod ancient_fruit;
mod ancient_sapling_loot;
mod ancient_tomes;
mod animal_interactions;
mod anvil_tweaks;
mod auto_walk;
mod automation_catalogue;
mod back_key;
mod bamboo_mats;
mod bookshelves;
mod bottled_cloud;
mod campfire_flight;
mod catalog_items;
mod celebratory_lamps;
mod chains_connect_blocks;
mod chorus_behavior;
mod chorus_generation;
mod chute;
mod color_runes_loot;
mod compressed_properties;
mod corundum;
mod crab_items;
mod cut_vine;
mod double_doors;
mod dragon_scales;
mod ender_watcher;
mod endermosh;
mod environmental_rules;
mod exchange;
mod fence_gates;
mod foliage;
mod framed_glass;
mod furniture;
mod glass_shards;
mod gold_bars;
mod grate;
mod gravisand;
mod hedges;
mod iron_rod;
mod japanese_palette;
mod ladders;
mod leaf_carpets;
mod map_washing;
mod metal_buttons;
mod mixed_exclusion;
mod mob_catalogue;
mod monster_box;
mod nether_spikes;
mod obsidian_plate;
mod oddities;
mod paper_decor;
mod parrot_eggs;
mod petals;
mod pig_litters;
mod pistons_move_tile_entities;
mod poison_potato;
mod potted_plants;
mod rainbow_lamps;
mod redstone_randomizer;
mod release_admission;
mod release_block_landings;
mod release_entity_traits;
mod release_goals;
mod release_ground_routes;
mod release_item_catalog;
mod release_saved_fields;
mod release_scaffold_settings;
mod release_settings;
mod release_support;
mod release_tool_properties;
mod release_trades;
mod renewable_spore_blossoms;
mod rope;
mod safer_creatures;
mod scaffold_replacement;
mod seed_pouch;
mod simple_harvest;
mod slabs_to_blocks;
mod slime_bucket;
mod spawner_replacer;
mod spiral_spires;
mod stone_clusters;
mod stone_palette;
mod thatch_landing;
mod torch_arrow;
mod trees;
mod trough;
mod trowel;
mod utility_items;
mod utility_recipe_flags;
mod variant_chests;
mod variant_furnaces;
mod vertical_planks;
mod vertical_slabs;
mod villagers_follow_emeralds;
mod water_sponge;
mod wood_controls;
mod wood_fences;
mod wood_hinges;
mod wood_logs;
mod wood_signs;
mod wooden_posts;
mod woodland;
mod world_generation;
mod world_vegetation;

use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    block_physics::{self, BlockPhysics},
    content::{self, Block, BlockMaterial, Content, Placement, State},
    items::{self, Item, Items},
};

const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

static CONTENT: OnceLock<Content> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();

const PILLAR_IDS: [&str; 4] = [
    "quark:sugar_cane_block",
    "quark:cactus_block",
    "quark:chorus_fruit_block",
    "quark:stick_block",
];

struct BlockSpec {
    path: &'static str,
    display_name: &'static str,
    /// Vanilla state used as the stock-client carrier and collision shape.
    physical: &'static str,
    /// Vanilla material template. Glass preserves Quark's default HARP note instrument; the
    /// charcoal block explicitly uses the coal block's BASEDRUM instrument.
    material_template: &'static str,
    sound_from: &'static str,
    map_color: &'static str,
    hardness: f32,
    blast_resistance: f32,
    tool_required: bool,
    pillar: bool,
}

// Registration order follows the original 4.1-489 CompressedBlocksModule.
const BLOCKS: [BlockSpec; 19] = [
    BlockSpec {
        path: "charcoal_block",
        display_name: "Charcoal Block",
        physical: "minecraft:coal_block",
        material_template: "minecraft:coal_block",
        sound_from: "minecraft:stone",
        map_color: "color_black",
        hardness: 5.0,
        blast_resistance: 10.0,
        tool_required: true,
        pillar: false,
    },
    BlockSpec {
        path: "sugar_cane_block",
        display_name: "Sugar Cane Block",
        physical: "minecraft:oak_log",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_log",
        map_color: "color_light_green",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: true,
    },
    BlockSpec {
        path: "cactus_block",
        display_name: "Cactus Block",
        physical: "minecraft:oak_log",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_log",
        map_color: "color_green",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: true,
    },
    BlockSpec {
        path: "chorus_fruit_block",
        display_name: "Chorus Fruit Block",
        physical: "minecraft:oak_log",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_log",
        map_color: "color_purple",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: true,
    },
    BlockSpec {
        path: "stick_block",
        display_name: "Stick Block",
        physical: "minecraft:oak_log",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_log",
        map_color: "wood",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: true,
    },
    BlockSpec {
        path: "golden_apple_crate",
        display_name: "Golden Apple Crate",
        physical: "minecraft:oak_planks",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_planks",
        map_color: "gold",
        hardness: 1.5,
        blast_resistance: 1.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "apple_crate",
        display_name: "Apple Crate",
        physical: "minecraft:oak_planks",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_planks",
        map_color: "color_red",
        hardness: 1.5,
        blast_resistance: 1.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "potato_crate",
        display_name: "Potato Crate",
        physical: "minecraft:oak_planks",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_planks",
        map_color: "color_orange",
        hardness: 1.5,
        blast_resistance: 1.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "carrot_crate",
        display_name: "Carrot Crate",
        physical: "minecraft:oak_planks",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_planks",
        map_color: "terracotta_orange",
        hardness: 1.5,
        blast_resistance: 1.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "golden_carrot_crate",
        display_name: "Golden Carrot Crate",
        physical: "minecraft:oak_planks",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_planks",
        map_color: "gold",
        hardness: 1.5,
        blast_resistance: 1.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "beetroot_crate",
        display_name: "Beetroot Crate",
        physical: "minecraft:oak_planks",
        material_template: "minecraft:glass",
        sound_from: "minecraft:oak_planks",
        map_color: "color_red",
        hardness: 1.5,
        blast_resistance: 1.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "cocoa_beans_sack",
        display_name: "Cocoa Beans Sack",
        physical: "minecraft:white_wool",
        material_template: "minecraft:glass",
        sound_from: "minecraft:white_wool",
        map_color: "color_brown",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "nether_wart_sack",
        display_name: "Nether Wart Sack",
        physical: "minecraft:white_wool",
        material_template: "minecraft:glass",
        sound_from: "minecraft:white_wool",
        map_color: "color_red",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "gunpowder_sack",
        display_name: "Gunpowder Sack",
        physical: "minecraft:white_wool",
        material_template: "minecraft:glass",
        sound_from: "minecraft:white_wool",
        map_color: "color_gray",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "berry_sack",
        display_name: "Berry Sack",
        physical: "minecraft:white_wool",
        material_template: "minecraft:glass",
        sound_from: "minecraft:white_wool",
        map_color: "color_red",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "glowberry_sack",
        display_name: "Glowberry Sack",
        // Full-cube light carrier; the native light interface sets the release's 14.
        physical: "minecraft:shroomlight",
        material_template: "minecraft:glass",
        sound_from: "minecraft:white_wool",
        map_color: "color_yellow",
        hardness: 0.5,
        blast_resistance: 0.5,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "blaze_lantern",
        display_name: "Blaze Lantern",
        physical: "minecraft:sea_lantern",
        material_template: "minecraft:glass",
        sound_from: "minecraft:glass",
        map_color: "color_yellow",
        hardness: 0.3,
        blast_resistance: 0.3,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "bonded_leather",
        display_name: "Bonded Leather",
        // Full-cube carrier; native fire properties provide lava ignition.
        physical: "minecraft:stone",
        material_template: "minecraft:glass",
        sound_from: "minecraft:white_wool",
        map_color: "color_orange",
        hardness: 0.4,
        blast_resistance: 0.4,
        tool_required: false,
        pillar: false,
    },
    BlockSpec {
        path: "bonded_rabbit_hide",
        display_name: "Bonded Rabbit Hide",
        physical: "minecraft:stone",
        material_template: "minecraft:glass",
        sound_from: "minecraft:white_wool",
        map_color: "terracotta_white",
        hardness: 0.4,
        blast_resistance: 0.4,
        tool_required: false,
        pillar: false,
    },
];

// CelebratoryLampsModule uses full-copy stone properties and default light 15.
// Froglight's physical flags match the full solid stone cube with emitted light;
// the independent material and physics override restore stone instrument and tool requirements.
const STONE_LAMP: BlockSpec = BlockSpec {
    path: "stone_lamp",
    display_name: "Stone Lamp",
    physical: "minecraft:ochre_froglight",
    material_template: "minecraft:stone",
    sound_from: "minecraft:stone",
    map_color: "stone",
    hardness: 1.5,
    blast_resistance: 6.0,
    tool_required: true,
    pillar: false,
};

const STONE_BRICK_LAMP: BlockSpec = BlockSpec {
    path: "stone_brick_lamp",
    display_name: "Stone Brick Lamp",
    material_template: "minecraft:stone_bricks",
    ..STONE_LAMP
};

fn is_air(state: u32) -> bool {
    crate::CONTENT.get().is_some_and(|content| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .iter()
            .any(|id| content.state(id) == Some(state))
    })
}

fn adjacent(pos: moddedmc_api::Pos, face: u8) -> Option<moddedmc_api::Pos> {
    let [dx, dy, dz] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(moddedmc_api::Pos {
        x: pos.x.checked_add(dx)?,
        y: pos.y.checked_add(dy)?,
        z: pos.z.checked_add(dz)?,
    })
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn change_count(bytes: &[u8], delta: i32) -> Option<Vec<u8>> {
    let mut fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(bytes).ok()?;
    let fastnbt::Value::Int(count) = fields.get_mut("count")? else {
        return None;
    };
    *count = count.checked_add(delta)?;
    match *count {
        0 => Some(Vec::new()),
        1.. => fastnbt::to_bytes(&fields).ok(),
        _ => None,
    }
}

fn item_id(stack: &[u8]) -> Option<String> {
    let mut fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(stack).ok()?;
    match fields.remove("id")? {
        fastnbt::Value::String(id) => Some(id),
        _ => None,
    }
}

fn module_enabled(file: &str) -> bool {
    use std::{fs, io::ErrorKind};

    let path = moddedmc_api::data_dir().join(file);
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|config| config.get("enabled")?.as_bool())
            .unwrap_or_else(|| {
                moddedmc_api::error(&format!("quark: invalid {file}; using release default"));
                true
            }),
        Err(err) if err.kind() == ErrorKind::NotFound => true,
        Err(err) => {
            moddedmc_api::error(&format!(
                "quark: cannot read {file}: {err}; using release default"
            ));
            true
        }
    }
}

struct Quark;

impl Mod for Quark {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_block_material()?;
        content.require_model_position_noise_tint()?;
        content.require_extension(content::WorldExtension::FluidId)?;
        content.require_extension(content::WorldExtension::Destroy)?;
        let physics = block_physics::require()?;
        physics.require_sound_profile()?;
        let items = items::require()?;
        items::require_defaults()?;
        items::require_vanilla_overrides()?;
        bookshelves::require()?;
        anvil_tweaks::require()?;
        ancient_tomes::require()?;
        color_runes_loot::require()?;
        trowel::require()?;
        torch_arrow::require(content)?;
        environmental_rules::require()?;
        water_sponge::require(content)?;
        if module_enabled("dragon-scales.json") {
            moddedmc_api::mobs::require_dragon_fight_drops()?;
            moddedmc_api::crafting::require()?.require_native_exact_remainders()?;
        }
        if module_enabled("slimes-to-magma-cubes.json") {
            moddedmc_api::mobs::require_slime_splits()?;
        }
        if module_enabled("vexes-die-with-their-masters.json")
            || module_enabled("zombie-villagers-on-normal.json")
        {
            moddedmc_api::mobs::require_mob_death_rules()?;
        }
        if module_enabled("horses-swim.json") {
            moddedmc_api::mobs::require_equine_swimming()?;
        }
        if module_enabled("armed-armor-stands.json") {
            moddedmc_api::mobs::require_armor_stands()?;
        }
        pig_litters::require()?;
        poison_potato::require(content)?;
        slime_bucket::require(content)?;
        seed_pouch::require(content)?;
        animal_interactions::require(content)?;
        parrot_eggs::require(content)?;
        if poison_potato::enabled()
            || slime_bucket::enabled()
            || animal_interactions::enabled()
            || parrot_eggs::active()
            || oddities::backpack_armor_stand_enabled()
        {
            use moddedmc_api::interaction::{self, InteractionExtension};
            interaction::require()?.require_extension(InteractionExtension::PreLivingUse)?;
        }
        campfire_flight::require(content)?;
        safer_creatures::require()?;
        slabs_to_blocks::require()?;
        mixed_exclusion::require()?;
        spawner_replacer::require()?;
        moddedmc_api::worldgen_configured_features::require_spring_filters()?;
        villagers_follow_emeralds::require()?;
        moddedmc_api::block_fire::require()?;
        moddedmc_api::items::require_compostability()?;
        moddedmc_api::villager_trades::require()?;
        crab_items::require()?;
        let _ = CONTENT.set(content);
        let _ = PHYSICS.set(physics);
        let _ = ITEMS.set(items);
        content.require_block_entityless()?;
        compressed_properties::require()?;
        celebratory_lamps::require()?;
        framed_glass::require(content)?;
        thatch_landing::require()?;
        japanese_palette::require(content, physics)?;
        map_washing::require()?;
        renewable_spore_blossoms::require()?;
        endermosh::require()?;
        ambient_discs::require()?;
        bottled_cloud::require(content, physics)?;
        scaffold_replacement::require()?;
        abacus::require()?;
        auto_walk::require()?;
        double_doors::require(content)?;
        ladders::require(content)?;
        moddedmc_api::interaction::require()?
            .require_extension(moddedmc_api::interaction::InteractionExtension::PreUseRay)?;
        simple_harvest::require(content)?;
        pistons_move_tile_entities::require(physics)?;
        chains_connect_blocks::require(physics)?;
        gold_bars::require()?;
        vertical_slabs::require()?;
        leaf_carpets::require(content, physics)?;
        petals::require(content)?;
        corundum::require(content)?;
        furniture::require(content)?;
        rainbow_lamps::require(content, physics)?;
        potted_plants::require(content)?;
        wood_logs::require(content)?;
        wooden_posts::require(content)?;
        foliage::require(content)?;
        woodland::require()?;
        trees::require(content)?;
        ancient_fruit::require()?;
        ancient_sapling_loot::require()?;
        chorus_behavior::require(content)?;
        chorus_generation::require()?;
        spiral_spires::require()?;
        stone_clusters::require()?;
        nether_spikes::require()?;
        monster_box::require(content)?;
        wood_signs::require(content)?;
        cut_vine::require(content)?;
        redstone_randomizer::require(content)?;
        metal_buttons::require(content)?;
        obsidian_plate::require(content)?;
        redstone_randomizer::require_redstone()?;
        ender_watcher::require(content)?;
        grate::require(content)?;
        gravisand::require(content)?;
        rope::require(content)?;
        trough::require(content)?;
        chute::require(content)?;
        mob_catalogue::require()?;
        oddities::require(content)?;
        oddities::tiny_potato::require(content)?;
        oddities::totem::require(content)?;
        oddities::pipe_routing::runtime::require(content)?;
        variant_furnaces::require()?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        mob_catalogue::register_goals()?;
        let content = CONTENT
            .get()
            .copied()
            .ok_or(RegistrationError::InvalidDefinition)?;
        let physics = PHYSICS
            .get()
            .copied()
            .ok_or(RegistrationError::InvalidDefinition)?;
        ITEMS
            .get()
            .copied()
            .ok_or(RegistrationError::InvalidDefinition)?
            .add_item(
                registry,
                &Item {
                    id: "quark:moss_paste",
                    display_name: "Moss Paste",
                    carrier: "minecraft:clay_ball",
                    model: "quark:item/moss_paste",
                },
            )?;
        // MidoriModule.loadComplete registers moss paste (not its block variants).
        items::require_compostability()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register(registry, "quark:moss_paste", 0.5)?;

        for spec in &BLOCKS {
            if spec.pillar {
                register_pillar(content, physics, registry, spec)?;
            } else {
                register_solid(content, physics, registry, spec)?;
            }
        }
        compressed_properties::register(registry)?;
        utility_items::register(registry)?;
        if module_enabled("vertical-planks.json") {
            vertical_planks::register(content, registry)?;
        }
        stone_palette::register(content, physics, registry)?;
        wood_logs::register(content, physics, registry)?;
        foliage::register(content, physics, registry)?;
        ancient_sapling_loot::register(registry)?;
        if module_enabled("no-more-lava-pockets.json") {
            moddedmc_api::worldgen_configured_features::require_spring_filters()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .exclude(registry, "minecraft:lava", false)?;
        }
        variant_chests::register(content, physics, registry)?;
        variant_furnaces::register(content, physics, registry)?;
        anvil_tweaks::register(registry)?;
        environmental_rules::register(registry)?;
        water_sponge::register(registry)?;
        if module_enabled("slimes-to-magma-cubes.json") {
            moddedmc_api::mobs::require_slime_splits()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .magma_on(registry, "minecraft:hot_floor")?;
        }
        if module_enabled("vexes-die-with-their-masters.json") {
            moddedmc_api::mobs::require_mob_death_rules()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .vexes_die_with_owner(registry);
        }
        if module_enabled("zombie-villagers-on-normal.json") {
            moddedmc_api::mobs::require_mob_death_rules()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .guaranteed_villager_infection(registry);
        }
        if module_enabled("horses-swim.json") {
            moddedmc_api::mobs::require_equine_swimming()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set_lift(registry, 0.1)?;
        }
        if module_enabled("armed-armor-stands.json") {
            moddedmc_api::mobs::require_armor_stands()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .enable_arms(registry);
        }
        pig_litters::register(registry)?;
        poison_potato::register(registry)?;
        safer_creatures::register(registry)?;
        slabs_to_blocks::register(registry)?;
        mixed_exclusion::register(registry)?;
        spawner_replacer::register(registry)?;
        villagers_follow_emeralds::register(registry)?;
        catalog_items::register(registry)?;
        color_runes_loot::register(registry)?;
        ancient_tomes::register(registry)?;
        slime_bucket::register(registry)?;
        seed_pouch::register(registry)?;
        if poison_potato::enabled()
            || slime_bucket::enabled()
            || animal_interactions::enabled()
            || parrot_eggs::active()
            || oddities::backpack_armor_stand_enabled()
        {
            use moddedmc_api::interaction::{self, UseResult};
            interaction::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .on_pre_use_living(registry, |args| {
                    for handler in [
                        slime_bucket::capture,
                        poison_potato::feed,
                        parrot_eggs::feed,
                        animal_interactions::interact,
                        oddities::backpack::armorstand::interact,
                    ] {
                        match handler(args) {
                            UseResult::Pass => {}
                            result => return result,
                        }
                    }
                    UseResult::Pass
                })?;
        }
        torch_arrow::register(registry)?;
        dragon_scales::register(registry)?;
        bottled_cloud::register(content, physics, registry)?;
        let mut native_uses = Vec::new();
        if bottled_cloud::active() {
            native_uses.push(bottled_cloud::BOTTLE);
        }
        if petals::active() {
            native_uses.push(petals::ITEM);
        }
        if environmental_rules::place_on_water() {
            native_uses.push(water_sponge::ITEM);
        }
        if !native_uses.is_empty() {
            moddedmc_api::native_item_use::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .on_use(registry, &native_uses, |action| {
                    match item_id(action.stack_nbt).as_deref() {
                        Some(water_sponge::ITEM) => water_sponge::place(action).is_some(),
                        Some(petals::ITEM) => petals::use_on_air(action).is_some(),
                        Some(bottled_cloud::BOTTLE) => bottled_cloud::collect(action),
                        _ => false,
                    }
                })?;
        }
        ancient_fruit::register(registry)?;
        parrot_eggs::register(registry)?;
        if bottled_cloud::active()
            || ancient_fruit::active()
            || mob_catalogue::soul_bead::active()
            || parrot_eggs::active()
        {
            moddedmc_api::interaction::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .on_item_use_stages(registry, |context, ticks| {
                    if let Some(variant) = parrot_eggs::variant(context.item) {
                        parrot_eggs::use_item(context, variant)
                    } else if context.item == mob_catalogue::soul_bead::ID {
                        mob_catalogue::soul_bead::use_item(context)
                    } else if bottled_cloud::is_item(context.item) {
                        bottled_cloud::place(context)
                    } else {
                        ancient_fruit::finish_fruit(context, ticks)
                    }
                })?;
        }
        oddities::register(content, physics, registry)?;
        oddities::tiny_potato::register(content, physics, registry)?;
        oddities::totem::register(registry)?;
        oddities::pipe_routing::runtime::register(content, physics, registry)?;
        automation_catalogue::register(content, physics, registry)?;
        let mut comparator_blocks = oddities::pipe_routing::runtime::active_ids().to_vec();
        if trough::active() {
            comparator_blocks.push(trough::ID);
        }
        if oddities::tiny_potato::active() {
            comparator_blocks.push(oddities::tiny_potato::ID);
        }
        if !comparator_blocks.is_empty() {
            content.on_replaced(registry, |world, event| {
                oddities::tiny_potato::replaced(world, event);
                oddities::pipe_routing::runtime::replaced(world, event);
                trough::replaced(world, event);
            })?;
            content.on_comparator_output(registry, &comparator_blocks, |world, pos, state| {
                if oddities::pipe_routing::runtime::is_pipe(state) {
                    oddities::pipe_routing::runtime::comparator(world, pos, state)
                } else if trough::is_trough(state) {
                    trough::comparator(world, pos)
                } else {
                    oddities::tiny_potato::comparator(world, pos, state)
                }
            })?;
        }
        moddedmc_api::interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_block(registry, |event| {
                if let Some(result) = metal_buttons::use_block(event) {
                    result
                } else if let Some(result) = furniture::stools::use_block(event) {
                    result
                } else if trough::is_trough(event.state) {
                    trough::use_block(event)
                } else if rope::is_rope(event.state) {
                    rope::use_block(event)
                } else if bottled_cloud::is_cloud(event.state) {
                    bottled_cloud::use_block(event)
                } else if oddities::pipe_routing::runtime::is_pipe(event.state) {
                    oddities::pipe_routing::runtime::use_block(event)
                } else {
                    oddities::tiny_potato::use_block(event)
                }
            })?;
        wooden_posts::register(content, physics, registry)?;
        wood_fences::register(content, physics, registry)?;
        wood_controls::register(content, physics, registry)?;
        wood_hinges::register(content, physics, registry)?;
        wood_signs::register(content, physics, registry)?;
        cut_vine::register(content, physics, registry)?;
        redstone_randomizer::register(content, physics, registry)?;
        chute::register(content, physics, registry)?;
        oddities::tiny_potato::register_item_input(registry)?;
        ender_watcher::register(registry)?;
        let mut active_blocks = Vec::new();
        if monster_box::active() {
            active_blocks.push(monster_box::ID);
        }
        if trough::active() {
            active_blocks.push(trough::ID);
        }
        if ender_watcher::active() {
            active_blocks.push(ender_watcher::ID);
        }
        if bottled_cloud::active() {
            active_blocks.push(bottled_cloud::BLOCK);
        }
        if !active_blocks.is_empty() {
            content.on_active_entity_tick_end(
                registry,
                &active_blocks,
                |world, time, pos, state, incarnation| {
                    if monster_box::is_box(state) {
                        monster_box::tick(world, pos, state, incarnation);
                    } else if trough::is_trough(state) {
                        trough::tick(world, time, pos, state, incarnation);
                    } else if bottled_cloud::is_cloud(state) {
                        bottled_cloud::tick(world, pos, state, incarnation);
                    } else {
                        ender_watcher::tick(world, pos, state);
                    }
                },
            )?;
        }
        gravisand::register(content, registry)?;
        redstone_randomizer::register_redstone(registry)?;
        world_vegetation::register(content, physics, registry)?;
        mob_catalogue::register(registry)?;
        moddedmc_api::services::released_entity_traits::publish(
            registry,
            "quark",
            release_entity_traits::contains,
        )?;
        moddedmc_api::entities::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_entity_inside(registry, |world, pos, state, actor| {
                obsidian_plate::entity_inside(world, pos, state, actor);
                chorus_behavior::entity_inside(world, pos, state, actor);
            })?;
        chorus_generation::register(registry)?;
        spiral_spires::register(registry)?;
        stone_clusters::register(registry)?;
        woodland::register(registry)?;
        nether_spikes::register(registry)?;
        monster_box::register(registry)?;
        iron_rod::register(content, physics, registry)?;
        hedges::register(content, physics, registry)?;
        content.on_neighbor_shape(registry, |args| {
            wooden_posts::neighbor_shape(&args)
                .or_else(|| hedges::neighbor_shape(&args))
                .or_else(|| cut_vine::neighbor_shape(&args))
                .or_else(|| variant_furnaces::neighbor_shape(&args))
                .or_else(|| grate::neighbor_shape(&args))
        })?;
        ladders::register(content, physics, registry)?;
        leaf_carpets::register(content, physics, registry)?;
        petals::register(content, physics, registry)?;
        corundum::register(content, physics, registry)?;
        let mut random_blocks = corundum::random_tick_blocks();
        chorus_behavior::register(registry, &mut random_blocks)?;
        trees::register(registry, &mut random_blocks)?;
        if !random_blocks.is_empty() {
            let blocks: Vec<_> = random_blocks.iter().map(String::as_str).collect();
            content.on_random_tick(registry, &blocks, |world, pos, state| {
                if !chorus_behavior::random_tick(world, pos, state)
                    && !trees::random_tick(world, pos, state)
                {
                    corundum::random_tick(world, pos, state);
                }
            })?;
        }
        furniture::register(content, physics, registry)?;
        fence_gates::register(content, physics, registry)?;
        rainbow_lamps::register(content, physics, registry)?;
        potted_plants::register(content, registry)?;
        crab_items::register(registry)?;
        content.on_can_survive(registry, can_survive)?;
        vertical_slabs::register(content, registry)?;
        thatch_landing::register(registry)?;
        paper_decor::register(content, physics, registry)?;
        celebratory_lamps::register(content, physics, registry)?;
        bookshelves::register(content, physics, registry)?;
        bamboo_mats::register(content, physics, registry)?;
        let tick: content::Tick = |world, tick, events| {
            furniture::stools::events(world, events);
            monster_box::forget_removed(world, events);
            mob_catalogue::clean_up(world, tick);
            mob_catalogue::soul_bead::tick(world);
            water_sponge::tick(world, tick);
            campfire_flight::tick(world);
            animal_interactions::tick(world);
            wood_signs::tick(world, events);
            oddities::tiny_potato::tick(world, tick, events);
            oddities::totem::tick(world, tick);
            oddities::pipe_routing::runtime::tick(world, events);
        };
        if oddities::tiny_potato::active() {
            content.on_tick_with_external_nbt(registry, tick)?;
        } else {
            content.on_tick(registry, tick)?;
        }
        framed_glass::register(content, physics, registry)?;
        gold_bars::register(content, physics, registry)?;
        glass_shards::register(
            content,
            physics,
            *ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?,
            registry,
        )?;
        renewable_spore_blossoms::register(registry)?;
        endermosh::register(registry)?;
        ambient_discs::register(registry)?;
        if ambient_discs::drop_enabled() || monster_box::extra_loot() {
            moddedmc_api::living_death::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .subscribe(registry, |death| {
                    let mut drops = ambient_discs::disc_drop(&death);
                    drops.extend(monster_box::drops(&death));
                    drops
                })?;
        }
        abacus::register(registry)?;
        moddedmc_api::interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_on_block(registry, |args| match args.item {
                "quark:diamond_heart" => mob_catalogue::use_heart(args),
                "quark:crab_bucket" => mob_catalogue::empty_bucket(args),
                slime_bucket::ID => slime_bucket::release(args),
                seed_pouch::ID => seed_pouch::use_pouch(args),
                "quark:trowel" => trowel::use_trowel(args),
                _ => abacus::use_abacus(args),
            })?;
        back_key::register(registry)?;
        auto_walk::register(registry)?;
        if module_enabled("soul-candles.json") {
            moddedmc_api::player_actions::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .add(
                    registry,
                    "quark:soul_candles",
                    "quark.hint.soul_fire_candles",
                    "key.keyboard.unknown",
                    moddedmc_api::player_actions::ACTION_PRESSED,
                    back_key::ignore,
                )?;
        }
        moddedmc_api::interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_pre_use_ray(registry, |ray| {
                furniture::stools::click(ray);
                scaffold_replacement::click(ray)
                    || ladders::click(ray)
                    || petals::click(ray)
                    || double_doors::click(ray)
                    || simple_harvest::click(ray)
            })?;
        pistons_move_tile_entities::register(physics, registry)?;
        chains_connect_blocks::register(physics, registry)?;
        map_washing::register(registry, vanilla_use_on_block)
    }
}

fn can_survive(world: content::World<'_>, pos: moddedmc_api::Pos, state: u32) -> bool {
    rope::can_survive(world, pos, state)
        && leaf_carpets::can_survive(world, pos, state)
        && petals::can_survive(world, pos, state)
        && bamboo_mats::can_survive(world, pos, state)
        && corundum::can_survive(world, pos, state)
        && world_vegetation::can_survive(world, pos, state)
        && redstone_randomizer::can_survive(world, pos, state)
        && metal_buttons::can_survive(world, pos, state)
        && obsidian_plate::can_survive(world, pos, state)
}

fn vanilla_use_on_block(
    args: &mut moddedmc_api::interaction::UseOnBlock<'_>,
) -> moddedmc_api::interaction::UseResult {
    match args.item {
        "filled_map" | "minecraft:filled_map" => map_washing::wash(args),
        _ => cut_vine::shear(args),
    }
}

fn register_solid(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    spec: &BlockSpec,
) -> Result<(), RegistrationError> {
    let id = format!("quark:{}", spec.path);
    let model = format!("quark:block/{}", spec.path);
    let item_model = format!("quark:item/{}", spec.path);
    let states = [State {
        properties: "",
        physical: spec.physical,
        model: &model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: IDENTITY,
        shape: &[],
    }];
    let block = Block {
        id: &id,
        display_name: spec.display_name,
        entity: "",
        item_model: &item_model,
        states: &states,
    };

    content.add_block(registry, &block, None)?;
    configure_block(content, physics, registry, &id, spec)
}

fn register_pillar(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    spec: &BlockSpec,
) -> Result<(), RegistrationError> {
    let id = format!("quark:{}", spec.path);
    let model = format!("quark:block/{}", spec.path);
    let item_model = format!("quark:item/{}", spec.path);
    let physical_y = format!("{}[axis=y]", spec.physical);
    let physical_z = format!("{}[axis=z]", spec.physical);
    let physical_x = format!("{}[axis=x]", spec.physical);
    // The first state is the vertical default, matching RotatedPillarBlock and Quark's JSON.
    let states = [
        State {
            properties: "axis=y",
            physical: &physical_y,
            model: &model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: IDENTITY,
            shape: &[],
        },
        State {
            properties: "axis=z",
            physical: &physical_z,
            model: &model,
            rotating_model: "",
            x: 90,
            y: 0,
            orientation: IDENTITY,
            shape: &[],
        },
        State {
            properties: "axis=x",
            physical: &physical_x,
            model: &model,
            rotating_model: "",
            x: 90,
            y: 90,
            orientation: IDENTITY,
            shape: &[],
        },
    ];
    let block = Block {
        id: &id,
        display_name: spec.display_name,
        entity: "",
        item_model: &item_model,
        states: &states,
    };

    content.add_block(registry, &block, Some(place_block))?;
    configure_block(content, physics, registry, &id, spec)
}

/// Native pane shapes share the host's connection and waterlogging machinery.
/// Use a display model so these panes do not occupy dedicated Create carriers.
fn register_pane(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    path: &str,
    display_name: &str,
    spec: &BlockSpec,
) -> Result<(), RegistrationError> {
    register_pane_with_template(
        content,
        physics,
        registry,
        path,
        display_name,
        spec,
        "minecraft:glass_pane",
    )
}

fn register_pane_with_template(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    path: &str,
    display_name: &str,
    spec: &BlockSpec,
    physical_template: &str,
) -> Result<(), RegistrationError> {
    let id = format!("quark:{path}");
    let post = format!("quark:block/{path}_post");
    let item_model = format!("quark:item/{path}");
    let variants: [(String, String); 32] = std::array::from_fn(|index| {
        let properties = pane_properties(index);
        let physical = format!("{physical_template}[{properties}]");
        (properties, physical)
    });
    let states = variants.each_ref().map(|(properties, physical)| State {
        properties,
        physical,
        model: "",
        rotating_model: &post,
        x: 0,
        y: 0,
        orientation: IDENTITY,
        shape: &[],
    });
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name,
            entity: "",
            item_model: &item_model,
            states: &states,
        },
        None,
    )?;
    configure_block(content, physics, registry, &id, spec)
}

fn pane_properties(index: usize) -> String {
    let flag = |bit: usize| ((index >> bit) & 1) == 1;
    format!(
        "east={},north={},south={},waterlogged={},west={}",
        flag(1),
        flag(0),
        flag(2),
        flag(4),
        flag(3)
    )
}

fn configure_block(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    id: &str,
    spec: &BlockSpec,
) -> Result<(), RegistrationError> {
    content.set_block_entityless(registry, id)?;
    content.skip_tick_events(registry, id)?;
    content.set_block_material(
        registry,
        id,
        &BlockMaterial {
            template: spec.material_template,
            hardness: None,
            map_color: Some(spec.map_color),
        },
    )?;
    physics.set(
        registry,
        id,
        spec.hardness,
        spec.blast_resistance,
        spec.tool_required,
        spec.sound_from,
    )?;
    if matches!(
        spec.path,
        "myalite"
            | "polished_myalite"
            | "myalite_bricks"
            | "chiseled_myalite_bricks"
            | "myalite_pillar"
    ) {
        stone_palette::tint_myalite(content, registry, id)?;
    }
    Ok(())
}

fn place_block(placement: Placement<'_>) -> Option<u32> {
    let content = *CONTENT.get()?;
    if let Some(state) = bamboo_mats::place(&placement)
        .or_else(|| wood_controls::place(&placement))
        .or_else(|| world_vegetation::place_ring(&placement))
        .or_else(|| rope::place(&placement))
        .or_else(|| grate::place(&placement))
        .or_else(|| iron_rod::place(&placement))
        .or_else(|| redstone_randomizer::place(&placement))
        .or_else(|| variant_furnaces::place(&placement))
        .or_else(|| oddities::tiny_potato::place(&placement))
        .or_else(|| oddities::pipe_routing::runtime::place(&placement))
    {
        return Some(state);
    }
    if content.state("quark:mud_brick_lattice[waterlogged=false]") == Some(placement.state) {
        let wet = placement.world.fluid_id(placement.position)? == "minecraft:water";
        return content.state(&format!("quark:mud_brick_lattice[waterlogged={wet}]"));
    }
    let axis = axis_for_face(placement.face)?;
    for id in PILLAR_IDS
        .into_iter()
        .chain(stone_palette::PILLAR_IDS)
        .chain(wood_logs::ids())
    {
        let default_state = format!("{id}[axis=y]");
        if content.state(&default_state) == Some(placement.state) {
            let selected_state = format!("{id}[axis={axis}]");
            return content.state(&selected_state);
        }
    }
    None
}

const fn axis_for_face(face: u8) -> Option<&'static str> {
    match face {
        0 | 1 => Some("y"),
        2 | 3 => Some("z"),
        4 | 5 => Some("x"),
        _ => None,
    }
}

moddedmc_api::export_mod!(Quark);
