//! Refined Storage startup, registration and command entry points.
use super::*;

impl Mod for RefinedStorage {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        moddedmc_api::services::require_host()?;
        grid_preferences::require()?;
        interface::automation::require()?;
        wireless::load_config();
        energy::load_config();
        wireless_energy::require()?;
        let content = content::require()?;
        content.require_extension(WorldExtension::Dimension)?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::NeighborSignal)?;
        content.require_block_material()?;
        content.require_native_block_loot()?;
        content.require_content_block_loot()?;
        content.require_sneak_use()?;
        content.require_extension(WorldExtension::ContentEntityReplacement)?;
        let block_item_defaults = release_catalog::require(content)?;
        content.require_extension(WorldExtension::Destroy)?;
        content.require_extension(WorldExtension::PlayerActorBlockDrops)?;
        content.require_extension(WorldExtension::Survival)?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_extension(WorldExtension::JournaledBlockItemPlacementPlan)?;
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::HandBlockStateTransaction)?;
        interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
        interaction.require_extension(InteractionExtension::PlayerPlaced)?;
        interaction.require_extension(InteractionExtension::BlockItemPlaced)?;
        interaction.require_extension(InteractionExtension::PlayerBlockPermission)?;
        interaction.require_extension(InteractionExtension::ItemUse)?;
        interaction.require_extension(InteractionExtension::ImmediateItemUse)?;
        interaction.require_extension(InteractionExtension::PreBlockUse)?;
        interaction.require_extension(InteractionExtension::Redstone)?;
        interaction.require_extension(InteractionExtension::BlockAttackStart)?;
        content.require_extension(WorldExtension::CompareState)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Players)?;
        let stacks = stacks::require()?;
        stacks.require_portable_block_entity()?;
        stacks.require_extension(StacksExtension::RegistryId)?;
        stacks.require_extension(StacksExtension::Component)?;
        let crafting = crafting::require()?;
        crafting.require_match_placement()?;
        crafting.require_selected_placement()?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::Taming)?;
        let effects = effects::require()?;
        effects.require_game_events()?;
        let _ = EARLY.set(Early {
            content,
            containers: containers::require()?,
            transfers: containers::require_transfers()?,
            mixed_item: containers::require_mixed_item_transfer()?,
            native_inventory: containers::require_native_inventory_transfer()?,
            player_transactions: player_transactions::require()?,
            multi_entity_cas: multi_entity_cas::require()?,
            multi_entity_player: multi_entity_cas::require_player()?,
            block_overflow_give: player_transactions::require_durable_block_overflow_give()?,
            crafting,
            recipe_transfers: moddedmc_api::managed_recipe_transfer::require()?,
            result_actions: inventory_menu::require_result_actions()?,
            catalogue: inventory_menu::require_managed_catalogue()?,
            catalogue_transfer: containers::require_catalogue_transfer()?,
            result_transfer: containers::require_menu_result_transfer()?,
            interaction,
            menus: inventory_menu::require_actions()?,
            cursor: inventory_menu::require_cursor()?,
            stacks,
            text: text_localization::require_stack_text()?,
            localization: text_localization::require()?,
            fluid_registry: fluid_world::require_registry()?,
            fluid_registration: fluid_world::require_registration()?,
            fluid_world: fluid_world::require()?,
            mixed_fluid: fluid_world::require_mixed_transfer()?,
            items: items::require()?,
            item_defaults: items::require_defaults()?,
            block_item_defaults,
            managed: inventory_menu::require_managed()?,
            entities,
            mobs,
            effects,
        });
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        grid_preferences::register(reg)?;
        item_storage::register(reg)?;
        let early = *EARLY.get().ok_or(RegistrationError::InvalidDefinition)?;
        blocks::register(early.content, early.block_item_defaults, reg)?;
        interface::automation::register(reg)?;
        early.content.on_content_block_loot(reg, disk::loot)?;
        disk::oversized_block::register(reg)?;
        constructor::drop_output::register(reg)?;
        energy::register_controller_items(early.content, early.interaction, reg)?;
        energy::register()?;
        wireless_energy::publish(reg)?;
        early.crafting.finish_recipes(
            reg,
            &release_finishers::FINISHERS.ids().collect::<Vec<_>>(),
            colors::finish,
        )?;
        for (id, label, carrier) in [
            (
                "refinedstorage:1k_storage_disk",
                "1k Storage Disk",
                "minecraft:music_disc_13",
            ),
            (
                "refinedstorage:4k_storage_disk",
                "4k Storage Disk",
                "minecraft:music_disc_cat",
            ),
            (
                "refinedstorage:16k_storage_disk",
                "16k Storage Disk",
                "minecraft:music_disc_blocks",
            ),
            (
                "refinedstorage:64k_storage_disk",
                "64k Storage Disk",
                "minecraft:music_disc_chirp",
            ),
            (
                "refinedstorage:creative_storage_disk",
                "Creative Storage Disk",
                "minecraft:music_disc_far",
            ),
            (
                "refinedstorage:1k_storage_part",
                "1k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:4k_storage_part",
                "4k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:16k_storage_part",
                "16k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:64k_storage_part",
                "64k Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:storage_housing",
                "Storage Housing",
                "minecraft:iron_nugget",
            ),
            (
                "refinedstorage:quartz_enriched_iron",
                "Quartz Enriched Iron",
                "minecraft:iron_ingot",
            ),
            (
                "refinedstorage:quartz_enriched_copper",
                "Quartz Enriched Copper",
                "minecraft:copper_ingot",
            ),
            ("refinedstorage:silicon", "Silicon", "minecraft:quartz"),
            (
                "refinedstorage:processor_binding",
                "Processor Binding",
                "minecraft:slime_ball",
            ),
            (
                "refinedstorage:raw_basic_processor",
                "Raw Basic Processor",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:raw_improved_processor",
                "Raw Improved Processor",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:raw_advanced_processor",
                "Raw Advanced Processor",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:basic_processor",
                "Basic Processor",
                "minecraft:comparator",
            ),
            (
                "refinedstorage:improved_processor",
                "Improved Processor",
                "minecraft:comparator",
            ),
            (
                "refinedstorage:advanced_processor",
                "Advanced Processor",
                "minecraft:comparator",
            ),
            (
                "refinedstorage:construction_core",
                "Construction Core",
                "minecraft:glowstone_dust",
            ),
            (
                "refinedstorage:destruction_core",
                "Destruction Core",
                "minecraft:redstone",
            ),
            ("refinedstorage:upgrade", "Upgrade", "minecraft:repeater"),
            (wrench::ID, "Wrench", "minecraft:iron_ingot"),
            (
                "refinedstorage:speed_upgrade",
                "Speed Upgrade",
                "minecraft:clock",
            ),
            (
                "refinedstorage:stack_upgrade",
                "Stack Upgrade",
                "minecraft:hopper",
            ),
            (regulator::ID, "Regulator Upgrade", "minecraft:comparator"),
            (
                constructor::AUTOCRAFTING_UPGRADE,
                "Autocrafting Upgrade",
                "minecraft:crafting_table",
            ),
            ("refinedstorage:pattern", "Pattern", "minecraft:paper"),
            (bridge::CARD, "Network Card", "minecraft:map"),
            (
                "refinedstorage:wireless_grid",
                "Wireless Grid",
                "minecraft:compass",
            ),
            (
                "refinedstorage:range_upgrade",
                "Range Upgrade",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:creative_range_upgrade",
                "Creative Range Upgrade",
                "minecraft:repeater",
            ),
            (
                "refinedstorage:wireless_autocrafting_monitor",
                "Wireless Autocrafting Monitor",
                "minecraft:compass",
            ),
            (
                "refinedstorage:creative_wireless_grid",
                "Creative Wireless Grid",
                "minecraft:compass",
            ),
            (
                "refinedstorage:creative_wireless_autocrafting_monitor",
                "Creative Wireless Autocrafting Monitor",
                "minecraft:compass",
            ),
            (
                "refinedstorage:silk_touch_upgrade",
                "Silk Touch Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                "refinedstorage:fortune_1_upgrade",
                "Fortune I Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                "refinedstorage:fortune_2_upgrade",
                "Fortune II Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                "refinedstorage:fortune_3_upgrade",
                "Fortune III Upgrade",
                "minecraft:enchanted_book",
            ),
            (
                configuration_card::ID,
                "Configuration Card",
                "minecraft:compass",
            ),
            (security_card::CARD, "Security Card", "minecraft:paper"),
            (
                "refinedstorage:64b_fluid_storage_disk",
                "64B Fluid Storage Disk",
                "minecraft:music_disc_13",
            ),
            (
                "refinedstorage:256b_fluid_storage_disk",
                "256B Fluid Storage Disk",
                "minecraft:music_disc_cat",
            ),
            (
                "refinedstorage:1024b_fluid_storage_disk",
                "1024B Fluid Storage Disk",
                "minecraft:music_disc_blocks",
            ),
            (
                "refinedstorage:4096b_fluid_storage_disk",
                "4096B Fluid Storage Disk",
                "minecraft:music_disc_chirp",
            ),
            (
                "refinedstorage:creative_fluid_storage_disk",
                "Creative Fluid Storage Disk",
                "minecraft:music_disc_far",
            ),
            (
                "refinedstorage:64b_fluid_storage_part",
                "64B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:256b_fluid_storage_part",
                "256B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:1024b_fluid_storage_part",
                "1024B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                "refinedstorage:4096b_fluid_storage_part",
                "4096B Fluid Storage Part",
                "minecraft:quartz",
            ),
            (
                security_card::FALLBACK,
                "Fallback Security Card",
                "minecraft:paper",
            ),
        ] {
            let item = Item {
                id,
                display_name: label,
                carrier,
                model: if security_card::is_card(id) {
                    "minecraft:item/paper"
                } else if id == bridge::CARD {
                    "minecraft:item/map"
                } else {
                    "minecraft:item/compass"
                },
            };
            if id == configuration_card::ID
                || id == wrench::ID
                || id == bridge::CARD
                || security_card::is_card(id)
                || disk::Tier::from_item(id).is_some_and(disk::Tier::fluid)
                || Opened::item(id, wireless_energy::Remote::default()).is_some()
            {
                let defaults = wireless::item_defaults(id, carrier)
                    .ok_or(RegistrationError::InvalidDefinition)?;
                early.item_defaults.add_item(reg, &item, &defaults)?;
            } else {
                early.items.add_item(reg, &item)?;
            }
        }
        wireless_energy::register_gauges(reg, early.items)?;
        inventory_menu::require_catalogue()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .bind(matrix_menu::valid, grid_search::click)?;
        let kind = early.menus.menus().register(reg, |_change| {})?;
        early.menus.on_action(reg, action)?;
        let matrix_kind = early.managed.register(
            reg,
            matrix_menu::changed,
            action,
            matrix_menu::valid,
            matrix_menu::accepts,
            matrix_menu::route,
        )?;
        let registered_wheel =
            moddedmc_api::native_screen::register_catalogue_wheel(reg, matrix_kind)?;
        moddedmc_api::native_screen::register_catalogue_insert(reg, matrix_kind)?;
        moddedmc_api::native_screen::register_catalogue_preview(reg, matrix_kind)?;
        early.interaction.on_use_block(reg, used)?;
        early
            .interaction
            .on_block_attack_start(reg, storage_monitor::attacked)?;
        early.interaction.on_item_use(reg, use_wireless)?;
        early.interaction.on_pre_use_on_block(reg, use_pre_block)?;
        early
            .interaction
            .on_use_on_block(reg, disk::oversized_block::use_on)?;
        early.interaction.on_use_item(reg, use_immediate_item)?;
        early.interaction.on_player_will_destroy(reg, destroyed)?;
        early
            .interaction
            .on_player_block_permission(reg, security_manager::block_permission)?;
        early
            .interaction
            .on_player_placed(reg, security_manager::placed)?;
        early
            .interaction
            .on_redstone(reg, redstone_signal, redstone_connects)?;
        if early.content.require_replaced().is_ok() {
            early.content.on_replaced(reg, pattern_station::replaced)?;
        }
        let local_provider_ticks = early.content.require_active_entity_tick_end().is_ok();
        if local_provider_ticks {
            early.content.on_active_entity_tick_end(
                reg,
                &[
                    "refinedstorage:autocrafter",
                    "refinedstorage:disk_interface",
                ],
                provider_clock::tick,
            )?;
        }
        early.content.on_tick(reg, tick)?;
        reg.add_command("refinedstorage", "Give a Refined Storage Controller", 0)?;
        RUNTIME
            .set(Runtime {
                content: early.content,
                containers: early.containers,
                transfers: early.transfers,
                mixed_item: early.mixed_item,
                native_inventory: early.native_inventory,
                player_transactions: early.player_transactions,
                multi_entity_cas: early.multi_entity_cas,
                multi_entity_player: early.multi_entity_player,
                block_overflow_give: early.block_overflow_give,
                crafting: early.crafting,
                recipe_transfers: early.recipe_transfers,
                result_actions: early.result_actions,
                catalogue: early.catalogue,
                catalogue_transfer: early.catalogue_transfer,
                result_transfer: early.result_transfer,
                menus: early.menus,
                cursor: early.cursor,
                stacks: early.stacks,
                text: early.text,
                localization: early.localization,
                fluid_registry: early.fluid_registry,
                fluid_registration: early.fluid_registration,
                fluid_world: early.fluid_world,
                mixed_fluid: early.mixed_fluid,
                tags: tags::require().ok(),
                kind,
                managed: early.managed,
                entities: early.entities,
                mobs: early.mobs,
                effects: early.effects,
                matrix_kind,
                registered_wheel,
                local_provider_ticks,
            })
            .map_err(|_| RegistrationError::DuplicateId)?;
        Ok(())
    }
    fn command(&self, _tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        command.player.map_or(0, |player| {
            i32::from(player.give_block("refinedstorage:controller"))
        })
    }
}
