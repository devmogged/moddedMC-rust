//! Mod registration and command dispatch for the backpack implementation.
use super::*;

impl Mod for Backpacks {
    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        if tag >= recovery::LIST {
            return recovery::command(tag, &command);
        }
        let (Some(player), Some(host), Ok(commands), Ok(content)) = (
            command.player,
            HOST.get(),
            moddedmc_api::commands::require(),
            content::require(),
        ) else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        let Some(index) = commands
            .integer(&command, "slot")
            .and_then(|slot| usize::try_from(slot - 1).ok())
            .filter(|&slot| slot < usize::from(MAX_UPGRADES))
        else {
            return 0;
        };
        let name = match tag {
            0 => None,
            1 => {
                let Some(name) = commands
                    .string(&command, "text")
                    .filter(|name| processing::valid_anvil_name(name))
                else {
                    command.reply("Use a name of at most 50 characters without control codes.");
                    return 0;
                };
                Some(name)
            }
            2 => Some(String::new()),
            _ => return 0,
        };
        let mut outcome = Err("Hold the backpack containing the anvil upgrade.");
        for entity_id in host.entities.players(world) {
            let Some(result) = host
                .entities
                .with_entity(world, entity_id, |entity| {
                    if !entity
                        .as_player()
                        .is_some_and(|p| p.name() == player.name())
                    {
                        return None;
                    }
                    Some((|| {
                        let (id, tier) = entity
                            .player_selected_slot()
                            .and_then(|slot| entity.player_inventory_stack(slot))
                            .as_deref()
                            .and_then(single_bag)
                            .ok_or("Hold the backpack containing the anvil upgrade.")?;
                        if !has_bag(world, entity, id, tier)
                            || closed_root(host, world, entity, id) != Some(true)
                        {
                            return Err("Close the backpack menu and hold its unique carrier.");
                        }
                        let _lock = STORE_LOCK
                            .lock()
                            .map_err(|_| "Backpack storage is unavailable.")?;
                        if ACTIVE
                            .lock()
                            .map_err(|_| "Backpack menu is unavailable.")?
                            .contains_key(&id)
                        {
                            return Err("Close the backpack menu first.");
                        }
                        let mut store = read(world).ok_or("Backpack storage is unavailable.")?;
                        if let Some(message) = store.root_lockout(id, tier) {
                            return Err(message);
                        }
                        if store.group_view(id, tier).is_some() {
                            return Err("Anvil upgrades require an unlinked backpack.");
                        }
                        let raw = store
                            .bags
                            .get_mut(&id)
                            .and_then(|bag| bag.upgrades.get_mut(index))
                            .and_then(Option::as_mut)
                            .ok_or("No anvil upgrade in that upgrade slot.")?;
                        let mut state = processing::Anvil::decode(raw)
                            .ok_or("No anvil upgrade in that upgrade slot.")?;
                        if state.slots[0].is_none() {
                            return Err("Put an item in the anvil base slot first.");
                        }
                        state.name = name.clone();
                        *raw = state
                            .encode(raw)
                            .ok_or("Anvil state could not be encoded.")?;
                        if !write(world, &store) {
                            return Err("Anvil name could not be saved.");
                        }
                        Ok(())
                    })())
                })
                .flatten()
            else {
                continue;
            };
            outcome = result;
            break;
        }
        match outcome {
            Ok(()) => {
                command.reply("Anvil name saved. Reopen the anvil upgrade to see the result.");
                1
            }
            Err(message) => {
                command.reply(message);
                0
            }
        }
    }
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_sneak_use()?;
        player_transactions::require_player_custody()?;
        moddedmc_api::block_output::require()?.require_protection()?;
        player_transactions::require_archive_cell_transfers()?;
        player_transactions::require_archive_placement_transfers()?;
        interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
        content::require()?.require_extension(content::WorldExtension::ContentEntityTransaction)?;
        content::require()?.require_extension(content::WorldExtension::Dimension)?;
        content::require()?.require_extension(content::WorldExtension::DescribeState)?;
        content::require()?.require_extension(content::WorldExtension::BlockEntities)?;
        interaction::require()?.require_extension(InteractionExtension::PreActions)?;
        content::require()?.require_extension(content::WorldExtension::Survival)?;
        content::require()?.require_extension(content::WorldExtension::MovementProperties)?;
        content::require()?.require_extension(content::WorldExtension::DimensionMinimumY)?;
        moddedmc_api::stacks::require_inspection()?;
        interaction::require_consumable_finish()?;
        interaction::require_durable_consumable()?;
        interaction::require_food_archive()?;
        interaction::require_durable_potion()?;
        moddedmc_api::fluid_world::require_tick_control()?;
        moddedmc_api::services::fluid_handlers::require()?;
        moddedmc_api::commands::require()?;
        moddedmc_api::resources::require()?.require_pack_resource_filter()?;
        moddedmc_api::container_loot::require()?.require_tables()?;
        let crafting = crafting::require()?;
        crafting.require_selected_placement()?;
        crafting.require_anvil()?;
        crafting.require_cooking()?;
        crafting.require_smithing_menu_ingredient()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::ItemLoss)?;
        entities.require_extension(EntitiesExtension::ItemExplosionImmunity)?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::Data)?;
        entities.require_extension(EntitiesExtension::WaterContact)?;
        entities.require_extension(EntitiesExtension::PlayerActivity)?;
        entities.require_extension(EntitiesExtension::Players)?;
        entities.require_extension(EntitiesExtension::MayBuild)?;
        entities.require_extension(EntitiesExtension::ScoreboardTags)?;
        let mobs = mobs::require()?;
        let effects = effects::require()?;
        effects.require_orb_debit()?;
        effects.require_entity_audio()?;
        mobs.require_extension(MobsExtension::Taming)?;
        interaction::require()?.require_extension(InteractionExtension::ImmediateItemUse)?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
        interaction::require()?.require_extension(InteractionExtension::ExplosionBlocks)?;
        interaction::require()?.require_extension(InteractionExtension::RecipeTaken)?;
        interaction::require()?.require_extension(InteractionExtension::RecipePermission)?;
        interaction::require()?.require_extension(InteractionExtension::RecipeDropped)?;
        interaction::require()?.require_extension(InteractionExtension::ExplosionResistance)?;
        mob_catcher::configure()?;
        moddedmc_api::containers::require()?.require_handler_probe()?;
        moddedmc_api::item_input::require()?.require_hopper_transfer()?;
        items::require_defaults()?;
        player_actions::require()?;
        player_transactions::require()?.require_equipment()?;
        let menus = inventory_menu::require_managed()?;
        menus.require_limits()?;
        menus.require_infinity()?;
        menus.require_conversion()?;
        inventory_menu::require_before_slots()?;
        inventory_menu::require_durable_checkpoint()?;
        let cursor = inventory_menu::require_cursor()?;
        let stacks = moddedmc_api::stacks::require()?;
        stacks.require_extension(moddedmc_api::stacks::StacksExtension::Match)?;
        stacks.require_extension(moddedmc_api::stacks::StacksExtension::Component)?;
        moddedmc_api::text_localization::require()?;
        moddedmc_api::stacks::require_displays()?;
        let tags = moddedmc_api::tags::require()?;
        let _ = HOST.set(Host {
            entities,
            mobs,
            effects,
            menus,
            screens: moddedmc_api::native_screen::require()?,
            cursor,
            stacks,
            ground: moddedmc_api::stacks::require_ground_entities()?,
            ground_placed: moddedmc_api::stacks::require_journaled_ground_placed()?,
            ground_item_custody: moddedmc_api::stacks::require_journaled_ground_item_custody()?,
            ground_custody: moddedmc_api::stacks::require_journaled_ground_custody()?,
            tags,
            saved: saved_data::require()?,
            transfers: player_transactions::require_archive_transfers()?,
            automation: moddedmc_api::containers::require_guarded_archive_transfer()?,
        });
        inception::configure();
        tier_config::configure();
        storage_config::configure();
        automation::configure();
        carried_storage::configure();
        nerfs::configure();
        tank::configure();
        pump::configure();
        xp::configure();
        processing::configure();
        magnet::configure();
        filters::configure();
        battery::configure();
        jukebox::configure();
        stack_effects::configure();
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        use moddedmc_api::commands::{self, Argument, Node};
        struct ItemEnabledRecipes;
        impl moddedmc_recipe_conditions::sophisticated::ReleasedRecipeGates for ItemEnabledRecipes {
            const SETS: &'static [moddedmc_recipe_conditions::sophisticated::GateSet<'static>] =
                release_item_conditions::ITEM_ENABLED;
        }
        moddedmc_recipe_conditions::sophisticated::register_reloadable::<ItemEnabledRecipes>(reg)?;
        recovery::register(reg)?;
        storage_config::register(reg)?;
        templates::register(reg)?;
        if let Ok(lifecycle) =
            moddedmc_api::lifecycle::require().and_then(|hooks| hooks.require_config_reload())
        {
            lifecycle.on_config_reload(reg, stack_effects::reload)?;
        }
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "backpackanvil",
                "Set the held backpack's anvil name",
                0,
                &[
                    Node {
                        parent: None,
                        name: "name",
                        argument: Argument::Literal,
                        tag: None,
                    },
                    Node {
                        parent: Some(0),
                        name: "slot",
                        argument: Argument::Integer {
                            min: 1,
                            max: i32::from(MAX_UPGRADES),
                        },
                        tag: Some(0),
                    },
                    Node {
                        parent: Some(1),
                        name: "text",
                        argument: Argument::String,
                        tag: Some(1),
                    },
                    Node {
                        parent: None,
                        name: "clear",
                        argument: Argument::Literal,
                        tag: None,
                    },
                    Node {
                        parent: Some(3),
                        name: "slot",
                        argument: Argument::Integer {
                            min: 1,
                            max: i32::from(MAX_UPGRADES),
                        },
                        tag: Some(2),
                    },
                ],
            )?;
        moddedmc_api::container_loot::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_tables(reg, loot::tables)?;
        let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
        let _ = KEY.set(host.saved.register(reg, "backpacks")?);
        placed_transfer::register(reg)?;
        dye::register_wash(reg)?;
        sleeping::register(reg)?;
        battery_external::register(reg)?;
        automation::register(reg)?;
        carried_storage::register(reg)?;
        let hooks = player_transactions::require_transfer_hooks()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        hooks.on_pickup(reg, transfers::pickup)?;
        hooks.on_block_pick_journaled(reg, transfers::journaled_block_pick)?;
        host.entities.on_item_loss(reg, item_loss)?;
        host.entities
            .on_item_explosion_immunity(reg, item_explosion_immunity)?;
        let interaction =
            interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        interaction.on_pre_mine(reg, tool_swapper::pre_mine)?;
        interaction.on_pre_attack(reg, tool_swapper::pre_attack)?;
        interaction.on_explosion_blocks(reg, protect_placed_explosion)?;
        interaction.on_recipe_taken(reg, recipe_taken)?;
        interaction.on_recipe_permission(reg, recipe_permission)?;
        interaction.on_recipe_dropped(reg, recipe_dropped)?;
        interaction.on_explosion_resistance(reg, placed_explosion_resistance)?;
        let _ = KIND.set(
            host.menus
                .register(reg, changed, action, valid, accepts, route)?,
        );
        if inventory_menu::require_managed_catalogue().is_ok()
            && let Ok(ghost) = inventory_menu::require_catalogue()
        {
            ghost.bind(valid, settings_sample_click)?;
        }
        let item_defaults =
            items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
        let bag_defaults = defaults("minecraft:paper", true, false)?;
        let netherite_defaults = defaults("minecraft:paper", true, true)?;
        let upgrade_defaults = defaults("minecraft:paper", false, false)?;
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: linked::LINKER,
                    display_name: "Ender Linker",
                    carrier: "minecraft:paper",
                    model: "minecraft:item/ender_eye",
                },
            )?;
        if moddedmc_api::stack_interactions::archive_binding_available() {
            // The shared Linker is native Backpacks content. Storage may add only its blank
            // link payload; the Backpack state, names and unrelated components remain intact.
            moddedmc_api::stack_interactions::allow_archive_binding(
                reg,
                linked::LINKER,
                "sophisticated-storage",
                *b"SSB1",
                12,
            )?;
            moddedmc_api::stack_interactions::allow_archive_binding(
                reg,
                linked::LINKER,
                "sophisticated-backpacks",
                linked::KEY_DOMAIN,
                12,
            )?;
        }
        if moddedmc_api::stack_interactions::archive_feedback_available() {
            // A Tank owns a separate fluid archive; do not grant its prefix to any other owner.
            moddedmc_api::stack_interactions::allow_additional_archive_binding(
                reg,
                linked::LINKER,
                "sophisticated-storage",
                *b"SST1",
                12,
            )?;
        }
        let base_defaults = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:paper".into())),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    Value::Int(16),
                )])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        item_defaults.add_item(
            reg,
            &Item {
                id: "sophisticatedbackpacks:upgrade_base",
                display_name: "Upgrade Base",
                carrier: "minecraft:paper",
                model: "minecraft:item/paper",
            },
            &base_defaults,
        )?;
        let dye_recipes = TIERS.map(|(name, _, _, _)| format!("{}{name}", dye::RECIPE_PREFIX));
        let mut recipe_ids = TIER_RECIPES.to_vec();
        recipe_ids.push(NETHERITE_RECIPE);
        recipe_ids.extend(release_finishers::FINISHERS.ids());
        recipe_ids.extend(dye_recipes.iter().map(String::as_str));
        recipe_ids.extend(sleeping::RECIPES);
        crafting::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .finish_recipes(reg, &recipe_ids, finish_recipe)?;
        crafting::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_native_serializers(
                reg,
                &[(linked::CLEAR_RECIPE, Some(linked::LINKER))],
                linked::clear_craft,
            )?;
        for (id, name, _, _) in TIERS {
            let logical = format!("{NS}{id}");
            item_defaults.add_item(
                reg,
                &Item {
                    id: &logical,
                    display_name: name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/bundle",
                },
                if release_tool_properties::FIRE_RESISTANT
                    .binary_search(&logical.as_str())
                    .is_ok()
                {
                    &netherite_defaults
                } else {
                    &bag_defaults
                },
            )?;
        }
        linked::register_paid_craft(reg)?;
        everlasting::register(reg)?;
        use moddedmc_api::stack_interactions;
        if stack_interactions::archive_available() {
            let key = *KEY.get().ok_or(RegistrationError::InvalidDefinition)?;
            let live = stack_interactions::world_available();
            for (id, ..) in TIERS {
                let id = format!("{NS}{id}");
                if live {
                    stack_interactions::register_world_archive::<transfers::QuickStash>(
                        reg, &id, key,
                    )?;
                } else {
                    stack_interactions::register_archive::<transfers::QuickStash>(reg, &id, key)?;
                }
            }
        }
        if stack_interactions::archive_commit_available() {
            let key = *KEY.get().ok_or(RegistrationError::InvalidDefinition)?;
            stack_interactions::on_archive_committed::<transfers::QuickStash>(reg, key)?;
        }
        let key = *KEY.get().ok_or(RegistrationError::InvalidDefinition)?;
        if stack_interactions::archive_feedback_available() {
            stack_interactions::on_archive_feedback::<linked::InventoryPresentation>(
                reg,
                key,
                linked::LINKER,
            )?;
        }
        if stack_interactions::archive_binding_available() {
            for (id, ..) in TIERS {
                let id = format!("{NS}{id}");
                stack_interactions::register_archive_binding::<linked::BlankLink>(
                    reg,
                    &id,
                    linked::LINKER,
                    key,
                )?;
                if stack_interactions::archive_split_binding_available() {
                    stack_interactions::register_archive_split_binding::<linked::SplitBlankLink>(
                        reg,
                        &id,
                        linked::LINKER,
                        key,
                    )?;
                }
            }
        } else if stack_interactions::fresh_pair_available() {
            for (id, ..) in TIERS {
                stack_interactions::register_fresh_pair::<linked::FreshPrimary>(
                    reg,
                    linked::LINKER,
                    &format!("{NS}{id}"),
                    key,
                )?;
            }
        }
        mob_backpacks::register(reg)?;
        for id in UPGRADE_ITEMS {
            let key = format!("{NS}{id}");
            let name = id.replace('_', " ");
            let (id, display_name) = if key == release_factories::SLEEPING_UPGRADE.0 {
                release_factories::SLEEPING_UPGRADE
            } else {
                (key.as_str(), name.as_str())
            };
            item_defaults.add_item(
                reg,
                &Item {
                    id,
                    display_name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
                &upgrade_defaults,
            )?;
        }
        let plain_items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for id in CONVERSION_ITEMS {
            plain_items.add_item(
                reg,
                &Item {
                    id: &format!("{NS}{id}"),
                    display_name: &id.replace('_', " "),
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_item(reg, use_item)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_pre_use_living(reg, |event| match mob_catcher::capture_click(event) {
                UseResult::Pass => worn::guest_click(event),
                result => result,
            })?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_pre_use_on_block(reg, |event| {
                // The SDK permits only one pre-use callback per mod. Preserve
                // container and mob interactions before falling back to placement.
                match mob_catcher::release(event) {
                    UseResult::Pass => match restock::use_on_block(event) {
                        UseResult::Pass => placed_transfer::placement_click(event),
                        result => result,
                    },
                    result => result,
                }
            })?;
        player_actions::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "sophisticatedbackpacks:capture_mob",
                "key.sophisticatedbackpacks.capture_mob",
                "key.keyboard.unknown",
                player_actions::ACTION_PRESSED,
                key_action,
            )?;
        player_actions::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_hover(
                reg,
                "sophisticatedbackpacks:open_backpack",
                "key.sophisticatedbackpacks.open_backpack",
                "key.keyboard.b",
                player_actions::ACTION_PRESSED,
                key_action,
                hover_action,
            )?;
        let actions =
            player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        actions.add(
            reg,
            "sophisticatedbackpacks:inventory_interaction",
            "key.sophisticatedbackpacks.inventory_interaction",
            "key.keyboard.c",
            player_actions::ACTION_PRESSED,
            key_action,
        )?;
        actions.add(
            reg,
            "sophisticatedbackpacks:tool_swap",
            "key.sophisticatedbackpacks.tool_swap",
            "key.keyboard.unknown",
            player_actions::ACTION_PRESSED,
            key_action,
        )?;
        for (index, key) in TOGGLE_KEYS.into_iter().enumerate() {
            actions.add(
                reg,
                key,
                &format!("key.sophisticatedbackpacks.toggle_upgrade_{}", index + 1),
                match index {
                    0 => "alt+key.keyboard.z",
                    1 => "alt+key.keyboard.x",
                    _ => "key.keyboard.unknown",
                },
                player_actions::ACTION_PRESSED,
                key_action,
            )?;
        }
        moddedmc_api::info("sophisticated_backpacks ready");
        Ok(())
    }
}
