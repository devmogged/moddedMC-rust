//! Player block and item interaction callbacks.
use super::*;

pub(super) fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(api) = RUNTIME.get().copied() else {
        return BlockUseResult::Fail;
    };
    if let Some(result) = portable_grid::use_block(api, ctx) {
        return result;
    }
    let Some((definition, _)) = blocks::kind(api.content, ctx.state) else {
        return BlockUseResult::Pass;
    };
    // The Relay registration now admits crouch+held use. Preserve the
    // previous skip for non-dyes and no-ops before ordinary binding/menu code.
    if let Some(result) = colors::relay_sneak_result(
        definition,
        ctx.sneaking,
        ctx.with_item,
        ctx.main_hand,
        || ctx.stack.count(),
        || {
            ctx.player
                .is_some_and(|player| player.player_inventory_item(40).is_some())
        },
        || colors::recolor(api.content, api.stacks, definition, ctx),
    ) {
        return result;
    }
    let held = if ctx.with_item && ctx.stack.count() > 0 {
        ctx.stack.read().and_then(|bytes| Stack::parse(&bytes))
    } else {
        None
    };
    if let Some((opened, item)) = held.as_ref().and_then(|item| {
        Opened::item(&item.id, wireless_energy::Remote::default()).map(|opened| (opened, item))
    }) {
        // Binding itself does not open storage or spend FE. Every later use
        // still validates the live controller, range and all player permissions.
        let Ok(_guard) = OPERATIONS.lock() else {
            return BlockUseResult::Fail;
        };
        if !ctx
            .world
            .entity_snapshot(ctx.position)
            .is_some_and(|view| view.state == ctx.state)
        {
            return BlockUseResult::Pass;
        }
        if item.count != 1 {
            return BlockUseResult::Consume;
        }
        let Some(binding) = ctx
            .world
            .dimension_id()
            .and_then(|dim| wireless::bind(dim, ctx.position))
        else {
            return BlockUseResult::Fail;
        };
        let Some(updated) = wireless_energy::rebind(&item.raw, &binding) else {
            return BlockUseResult::Fail;
        };
        if !ctx.stack.write(&updated) {
            return BlockUseResult::Fail;
        }
        let target = if definition.role == Role::Controller {
            "Controller"
        } else {
            "network device"
        };
        ctx.action_bar(&format!("{} bound to this {target}", opened.label()));
        return BlockUseResult::Success;
    }
    if ctx.sneaking && ctx.with_item && colors::has_palette(definition.base()) {
        return colors::recolor(api.content, api.stacks, definition, ctx)
            .unwrap_or(BlockUseResult::Pass);
    }
    if !ctx.main_hand
        && !(definition.role == Role::StorageMonitor && ctx.with_item && ctx.stack.count() > 0)
    {
        return BlockUseResult::Pass;
    }
    if !current_block(api, ctx.world, ctx.position, definition.role) {
        return BlockUseResult::Fail;
    }
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return BlockUseResult::Fail;
    };
    let role = definition.role;
    let Ok(_guard) = OPERATIONS.lock() else {
        return BlockUseResult::Fail;
    };
    if role != Role::Cable
        && !security_manager::can_open(api, ctx.world, ctx.position, role, &player)
    {
        ctx.action_bar("No permission to open this network device");
        return BlockUseResult::Success;
    }
    match role {
        Role::Constructor => constructor::use_block(api, ctx, &player, held.as_ref()),
        Role::SecurityManager => security_manager::use_block(api, ctx, &player, held.as_ref()),
        Role::NetworkTransmitter => bridge::use_block(api, ctx, &player, held.as_ref()),
        Role::NetworkReceiver => BlockUseResult::Pass,
        Role::Interface => interface::menu::use_block(api, ctx, &player, held.as_ref()),
        Role::DiskInterface => disk_interface::use_block(api, ctx, &player, held.as_ref()),
        Role::Drive => {
            if let Some(item) = held {
                if disk::Tier::from_item(&item.id).is_some() {
                    if disk::load_cartridge(&item).is_none() {
                        ctx.action_bar("Invalid or damaged storage disk");
                        return BlockUseResult::Success;
                    }
                    let prepared = disk::prepare_update(ctx.world, ctx.position, |drive| {
                        drive.install(&item).then_some(())
                    });
                    if prepared.is_some_and(|(snapshot, replacement, ())| {
                        player_storage::debit_held(
                            api,
                            ctx,
                            &item,
                            1,
                            ctx.position,
                            &snapshot,
                            &replacement,
                        )
                    }) {
                        ctx.action_bar("Storage disk installed and contents mounted");
                    } else {
                        ctx.action_bar("Drive is full, missing or changed");
                    }
                    return BlockUseResult::Success;
                }
                return BlockUseResult::TryEmptyHand;
            }
            if ctx.sneaking {
                // Ejection commits the cartridge and inventory slot together.
                let removed = disk::prepare_update(ctx.world, ctx.position, |drive| {
                    let index = drive.disks.iter().rposition(Option::is_some)?;
                    drive.eject(index)
                });
                if let Some((snapshot, replacement, disk)) = removed {
                    let item = disk.item();
                    if !item.as_ref().is_some_and(|bytes| {
                        player_storage::receive(
                            api,
                            &player,
                            ctx.world,
                            ctx.position,
                            &snapshot,
                            &replacement,
                            bytes,
                        )
                    }) {
                        ctx.action_bar("Disk delivery unavailable; storage unchanged");
                    } else {
                        ctx.action_bar("Storage disk and contents ejected");
                    }
                } else {
                    ctx.action_bar("No storage disk installed");
                }
                return BlockUseResult::Success;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Grid | Role::CraftingGrid | Role::PatternGrid => {
            match graph(api, ctx.world, ctx.position) {
                Ok(_) => {}
                Err(network::Error::MissingController)
                    if matches!(role, Role::Grid | Role::CraftingGrid)
                        && bridge::with_wired_grid(
                            api,
                            ctx.world,
                            ctx.position,
                            None,
                            |_, _, _| Some(()),
                        )
                        .is_some() => {}
                Err(network::Error::MissingController)
                    if role == Role::Grid
                        && bridge::relayed::resolve(api, ctx.world, ctx.position, None)
                            .is_some() => {}
                Err(_) => {
                    ctx.action_bar("Grid unavailable: exactly one controller is required and the device must have power");
                    return BlockUseResult::Success;
                }
            }
            if let Some(item) = held {
                if role == Role::PatternGrid && item.id == "refinedstorage:pattern" && !ctx.sneaking
                {
                    if item.count != 1 {
                        ctx.action_bar("Encode one blank Pattern at a time");
                        return BlockUseResult::Success;
                    }
                    if processing::load_editor(ctx.world, ctx.position)
                        .is_some_and(|editor| editor.enabled)
                    {
                        let Some(editor) = processing::load_editor(ctx.world, ctx.position) else {
                            return BlockUseResult::Fail;
                        };
                        if editor.pattern.inputs.iter().all(Option::is_none) {
                            ctx.action_bar("Processing Pattern needs an input");
                            return BlockUseResult::Success;
                        }
                        let Some(data) =
                            autocrafting::Installed::Processing(editor.pattern).fresh_item_data()
                        else {
                            ctx.action_bar("Pattern needs a valid output");
                            return BlockUseResult::Success;
                        };
                        if ctx.stack.set_data(&data) {
                            ctx.action_bar("Refined Storage processing Pattern encoded");
                        } else {
                            ctx.action_bar("Processing Pattern data could not be saved");
                        }
                        return BlockUseResult::Success;
                    }
                    let pattern_type = pattern_type(ctx.world, ctx.position);
                    if matches!(
                        pattern_type,
                        Some(
                            special::PatternType::Stonecutter | special::PatternType::SmithingTable
                        )
                    ) {
                        let Some(editor) = special::load(ctx.world, ctx.position) else {
                            return BlockUseResult::Fail;
                        };
                        let pattern = special_pattern(api, ctx.world, &editor);
                        let Some(data) = pattern
                            .as_ref()
                            .and_then(autocrafting::Installed::fresh_item_data)
                        else {
                            ctx.action_bar(
                                if pattern_type == Some(special::PatternType::Stonecutter) {
                                    "Select a stonecutter result to encode"
                                } else {
                                    "No matching smithing recipe to encode"
                                },
                            );
                            return BlockUseResult::Success;
                        };
                        if ctx.stack.set_data(&data) {
                            ctx.action_bar("Refined Storage Pattern encoded");
                        } else {
                            ctx.action_bar("Pattern data could not be saved");
                        }
                        return BlockUseResult::Success;
                    }
                    let Some(grid) = craft::load(ctx.world, ctx.position) else {
                        return BlockUseResult::Fail;
                    };
                    let Some(recipe) = selected_matching_recipe(api.crafting, ctx.world, &grid)
                    else {
                        ctx.action_bar("No matching crafting recipe to encode");
                        return BlockUseResult::Success;
                    };
                    if grid.placement(api.crafting, ctx.world, &recipe).is_none() {
                        ctx.action_bar("Recipe placement unavailable for this recipe");
                        return BlockUseResult::Success;
                    }
                    let Some(record) = autocrafting::RecipePattern::from_live(grid, &recipe) else {
                        return BlockUseResult::Fail;
                    };
                    let Some(data) = autocrafting::Installed::Crafting(record).fresh_item_data()
                    else {
                        return BlockUseResult::Fail;
                    };
                    if ctx.stack.set_data(&data) {
                        ctx.action_bar("Pattern encoded with actual recipe identity and output");
                    } else {
                        ctx.action_bar("Pattern encoding could not be persisted");
                    }
                    return BlockUseResult::Success;
                }
                if role == Role::PatternGrid {
                    return BlockUseResult::TryEmptyHand;
                }
                if matches!(role, Role::Grid | Role::CraftingGrid)
                    && fluid_storage::deposit_held(api, ctx, &player, &item, None)
                {
                    return BlockUseResult::Success;
                }
                if disk::Tier::from_item(&item.id).is_some() {
                    ctx.action_bar("Install storage disks into a connected Disk Drive");
                    return BlockUseResult::Success;
                }
                let Ok(net) = graph(api, ctx.world, ctx.position) else {
                    ctx.action_bar("Connect a single Controller and a Disk Drive");
                    return BlockUseResult::Success;
                };
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    ctx.position,
                    &player,
                    security_manager::Permission::Insert,
                ) {
                    ctx.action_bar("No permission to insert resources");
                    return BlockUseResult::Success;
                }
                let (accepted, voided) = network_insert_held(api, ctx, &net, &item, player.name());
                if voided == 0 {
                    ctx.action_bar(&format!("Stored {accepted} items in network storage"));
                } else {
                    ctx.action_bar(&format!(
                        "Stored {} items in network storage; voided {voided}",
                        accepted - voided
                    ));
                }
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                ctx.action_bar("Grid unavailable: exactly one controller is required");
            }
            BlockUseResult::Success
        }
        Role::Autocrafter => {
            if let Some(item) = held {
                if item.id == "refinedstorage:speed_upgrade" {
                    let prepared = autocrafting::prepare_update(ctx.world, ctx.position, |state| {
                        state.install_upgrade(&item).then_some(())
                    });
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Upgrade installed"
                            } else {
                                "Upgrade installation unavailable; Autocrafter unchanged"
                            }
                        }
                        None => "Autocrafter already has four speed upgrades",
                    });
                    return BlockUseResult::Success;
                }
                if item.id != "refinedstorage:pattern" {
                    return BlockUseResult::TryEmptyHand;
                }
                if item.count != 1 {
                    ctx.action_bar("Install one encoded Pattern at a time");
                    return BlockUseResult::Success;
                }
                if ctx.stack.data().is_none() {
                    ctx.action_bar("This Pattern is blank; encode it at a Pattern Grid");
                    return BlockUseResult::Success;
                };
                let Some(pattern) = autocrafting::MappedCard::parse(&item.raw) else {
                    ctx.action_bar("Invalid saved Pattern recipe");
                    return BlockUseResult::Success;
                };
                let resolves = match &pattern.recipe {
                    autocrafting::Installed::Crafting(recipe) => {
                        unique_recipe(api.crafting, ctx.world, recipe)
                    }
                    autocrafting::Installed::Processing(_) => true,
                    autocrafting::Installed::Stonecutter(_)
                    | autocrafting::Installed::SmithingTable(_) => {
                        pattern_layout(api, ctx.world, &pattern).is_some()
                    }
                };
                if !resolves {
                    ctx.action_bar("Pattern recipe is missing or has a conflicting definition");
                    return BlockUseResult::Success;
                }
                let prepared = autocrafting::prepare_update(ctx.world, ctx.position, |state| {
                    state.install(pattern).then_some(())
                });
                ctx.action_bar(match prepared {
                    Some((snapshot, replacement, ())) => {
                        if player_storage::debit_held(
                            api,
                            ctx,
                            &item,
                            1,
                            ctx.position,
                            &snapshot,
                            &replacement,
                        ) {
                            "Autocrafter Pattern installed"
                        } else {
                            "Pattern installation unavailable; Autocrafter unchanged"
                        }
                    }
                    None => "Autocrafter is full",
                });
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                ctx.action_bar("Autocrafter configuration unavailable");
            }
            BlockUseResult::Success
        }
        Role::Importer | Role::Exporter => {
            if let Some(item) = held {
                let exporter = role == Role::Exporter;
                if ctx.sneaking {
                    let result = transfer::update(ctx.world, ctx.position, exporter, |port| {
                        port.filters.remove(&item)
                    });
                    ctx.action_bar(if result {
                        "Removed transfer filter"
                    } else {
                        "Filter unchanged"
                    });
                } else if transfer::Upgrade::from_item(&item.id).is_some() {
                    if !exporter && item.id == constructor::AUTOCRAFTING_UPGRADE {
                        ctx.action_bar("Autocrafting Upgrade requires an Exporter");
                        return BlockUseResult::Success;
                    }
                    let prepared = transfer::prepare(ctx.world, ctx.position, exporter, |port| {
                        port.install_item(&item).then_some(())
                    });
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Transfer speed upgraded"
                            } else {
                                "Upgrade installation unavailable; port unchanged"
                            }
                        }
                        None => "Already at maximum speed",
                    });
                } else {
                    let changed =
                        transfer::update(ctx.world, ctx.position, exporter, |port| port.add(&item));
                    ctx.action_bar(if changed {
                        "Filter ghost item configured"
                    } else {
                        "Filter already present or full"
                    });
                }
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::StorageMonitor => {
            if let Some(item) = held {
                if ctx.sneaking {
                    return BlockUseResult::TryEmptyHand;
                }
                if storage_monitor::insert_fluid(api, ctx, &player, &item).is_some() {
                    return BlockUseResult::Success;
                }
                let moved = storage_monitor::insert(api, ctx, &player, &item);
                if moved > 0 {
                    ctx.action_bar(&format!("Inserted {moved} items"));
                }
                return BlockUseResult::Success;
            }
            if !ctx.main_hand {
                return BlockUseResult::Pass;
            }
            if storage_monitor::repeat_insert(api, ctx, &player).is_some() {
                return BlockUseResult::Success;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Detector => {
            if let Some(item) = held {
                let set =
                    detector::update(ctx.world, ctx.position, |config| config.set_filter(&item));
                ctx.action_bar(if set {
                    "Detector filter set"
                } else {
                    "Filter unchanged"
                });
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Destructor => {
            if let Some(item) = held {
                if ctx.sneaking {
                    let removed = destructor::update(ctx.world, ctx.position, |config| {
                        let Some(index) = config.filters.iter().position(|entry| {
                            entry.as_ref().is_some_and(|entry| entry.same_item(&item))
                        }) else {
                            return false;
                        };
                        config.set_filter(index, None)
                    });
                    ctx.action_bar(if removed {
                        "Removed filter"
                    } else {
                        "Filter unchanged"
                    });
                } else if destructor::Upgrade::from_item(&item.id).is_some() {
                    let prepared = settings::prepare::<destructor::Destructor, _>(
                        ctx.world,
                        ctx.position,
                        |config| config.install_item(&item).then_some(()),
                    );
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Upgrade installed"
                            } else {
                                "Upgrade installation unavailable; Destructor unchanged"
                            }
                        }
                        None => "No room for this upgrade",
                    });
                } else {
                    let added =
                        destructor::update(ctx.world, ctx.position, |config| config.add(&item));
                    ctx.action_bar(if added {
                        "Filter ghost item configured"
                    } else {
                        "Filter already present or full"
                    });
                }
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Controller => {
            if !ctx.with_item || ctx.stack.count() == 0 {
                if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                    ctx.action_bar("Controller network incomplete or conflicting");
                }
                BlockUseResult::Success
            } else {
                BlockUseResult::Pass
            }
        }
        Role::External => {
            if let Some(item) = held {
                let changed = transfer::update_external(ctx.world, ctx.position, |policy| {
                    if ctx.sneaking {
                        policy.filters.remove(&item)
                    } else {
                        policy.add(&item)
                    }
                });
                ctx.action_bar(if changed {
                    "External Storage item filter changed"
                } else {
                    "External Storage item filter unchanged or full"
                });
                return BlockUseResult::Success;
            }
            if ctx.with_item {
                return BlockUseResult::TryEmptyHand;
            }
            if !show(&player, ctx.world, ctx.position, 0, Opened::AtBlock) {
                ctx.action_bar("External Storage configuration unavailable");
            }
            BlockUseResult::Success
        }
        Role::Storage => {
            let Some(tier) = disk::Tier::from_block(definition.id) else {
                return BlockUseResult::Fail;
            };
            if let Some(item) = held {
                if tier.fluid() {
                    if fluid_storage::deposit_held(api, ctx, &player, &item, Some(tier)) {
                        return BlockUseResult::Success;
                    }
                    return BlockUseResult::TryEmptyHand;
                }
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    ctx.position,
                    &player,
                    security_manager::Permission::Insert,
                ) {
                    ctx.action_bar("No permission to insert resources");
                    return BlockUseResult::Success;
                }
                let prepared = storage_policy::Target::at(ctx.world, ctx.position, Some(tier))
                    .and_then(|target| {
                        target.prepare_move_as(
                            ctx.world,
                            &item,
                            item.count,
                            true,
                            Some(player.name()),
                        )
                    });
                let moved = prepared.map_or_else(
                    storage_policy::Moved::default,
                    |(snapshot, replacement, moved)| {
                        if player_storage::debit_held(
                            api,
                            ctx,
                            &item,
                            moved.accepted,
                            ctx.position,
                            &snapshot,
                            &replacement,
                        ) {
                            moved
                        } else {
                            storage_policy::Moved::default()
                        }
                    },
                );
                let voided = moved.accepted - moved.stored;
                if voided == 0 {
                    ctx.action_bar(&format!(
                        "Stored {} items inside this Storage Block",
                        moved.stored
                    ));
                } else {
                    ctx.action_bar(&format!(
                        "Stored {} items inside this Storage Block; voided {voided}",
                        moved.stored
                    ));
                }
                return BlockUseResult::Success;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Wireless => {
            if let Some(item) = held {
                if matches!(item.id.as_str(), wireless::RANGE | wireless::CREATIVE_RANGE) {
                    let prepared = settings::prepare::<wireless::Transmitter, _>(
                        ctx.world,
                        ctx.position,
                        |state| state.install(&item).then_some(()),
                    );
                    ctx.action_bar(match prepared {
                        Some((snapshot, replacement, ())) => {
                            if player_storage::debit_held(
                                api,
                                ctx,
                                &item,
                                1,
                                ctx.position,
                                &snapshot,
                                &replacement,
                            ) {
                                "Wireless Transmitter range upgraded"
                            } else {
                                "Upgrade installation unavailable; transmitter unchanged"
                            }
                        }
                        None => "Wireless Transmitter has no room for this upgrade",
                    });
                    return BlockUseResult::Success;
                }
                return BlockUseResult::TryEmptyHand;
            }
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Monitor | Role::AutocrafterManager | Role::Relay => {
            let _ = show(&player, ctx.world, ctx.position, 0, Opened::AtBlock);
            BlockUseResult::Success
        }
        Role::Cable => BlockUseResult::Pass,
    }
}

/// An unresolved network has no resource or task authority. Do not register
/// a live network session or expose any actionable slots for this view.
pub(super) fn show_inactive_wireless(
    api: Runtime,
    player: &Player<'_>,
    world: World<'_>,
    opened: Opened,
) -> bool {
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    if !api.menus.open(
        player,
        api.kind,
        id,
        opened.label(),
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; MENU_SLOTS],
            controls: &[],
        },
        || Some(vec![None; MENU_SLOTS]),
    ) {
        return false;
    }
    if let Ok(mut sessions) = SESSIONS.lock() {
        sessions.retain(|_, session| session.owner != player.name());
        HAS_MONITOR_SESSIONS.store(
            sessions.values().any(|s| s.role == Role::Monitor),
            Ordering::Release,
        );
        bridge::HAS_VIEWS.store(
            sessions.values().any(|s| s.bridge_status.is_some()),
            Ordering::Release,
        );
    }
    true
}

pub(super) fn use_wireless(ctx: &mut ItemUse<'_>) -> ItemUseResult {
    if ctx.phase != ItemUsePhase::Start
        || Opened::item(ctx.item, wireless_energy::Remote::default()).is_none()
    {
        return ItemUseResult::Pass;
    };
    let Some(entity) = ctx.player else {
        return ItemUseResult::Handled;
    };
    let Some(player) = entity.as_player() else {
        return ItemUseResult::Handled;
    };
    let Some(api) = RUNTIME.get().copied() else {
        return ItemUseResult::Handled;
    };
    let slot = if ctx.main_hand {
        let Some(slot) = entity.player_selected_slot().filter(|slot| *slot < 9) else {
            return ItemUseResult::Handled;
        };
        slot
    } else {
        40
    };
    let bound = ctx.stack.data().as_deref().and_then(wireless::bound);
    let foreign = bound
        .as_ref()
        .filter(|(dimension, _)| dimension != player.dimension())
        .and_then(|(dimension, _)| bridge::WorldKey::find(dimension));
    let remote = wireless_energy::Remote::new(slot, bound.as_ref().map(|(_, at)| *at), foreign);
    let Some(opened) = Opened::item(ctx.item, remote) else {
        return ItemUseResult::Handled;
    };
    let root = match bound {
        None => {
            moddedmc_api::info(
                "refinedstorage: use the wireless item on a network device to bind it",
            );
            None
        }
        Some((dimension, _))
            if (player.dimension() != dimension && foreign.is_none())
                || ctx.world.dimension_id() != Some(player.dimension()) =>
        {
            moddedmc_api::info("refinedstorage: wireless item bound to a different dimension");
            None
        }
        Some((_, anchor)) => {
            let access =
                match resolve_wireless_site(api, ctx.world, &player, anchor, foreign, opened) {
                    Ok(access) => access,
                    Err(()) => {
                        player.action_bar("No permission to open this network device");
                        return ItemUseResult::Handled;
                    }
                };
            if let Some(access) = access {
                if with_grid_network(api, ctx.world, access.site, access.wired, |source, net| {
                    Some(
                        security_manager::can_open(
                            api,
                            source,
                            net.controller,
                            Role::Controller,
                            &player,
                        ) && (!access.wired.is_some_and(bridge::WiredGrid::secured_monitor)
                            || security_manager::allowed(
                                api,
                                source,
                                net.controller,
                                &player,
                                security_manager::Permission::Autocrafting,
                            )),
                    )
                }) != Some(true)
                {
                    player.action_bar("No permission to open this network device");
                    return ItemUseResult::Handled;
                }
                Some(access)
            } else {
                moddedmc_api::info(
                    "refinedstorage: controller unavailable or outside powered transmitter range",
                );
                None
            }
        }
    };
    // Serialize a protected opening with this owner's live Card edits and
    // recheck the same link and OPEN permission before spending the real battery.
    let _protected_open = match root.and_then(|access| {
        access
            .wired
            .filter(|wired| wired.secured())
            .map(|link| (access.site, link))
    }) {
        Some((site, link)) => {
            let Ok(guard) = OPERATIONS.lock() else {
                return ItemUseResult::Handled;
            };
            let permissions: &[security_manager::Permission] = if link.secured_monitor() {
                &monitor::SECURED_PERMISSIONS
            } else {
                &[security_manager::Permission::Open]
            };
            if !current_wireless_site(api, ctx.world, &player, opened)
                .is_some_and(|access| access.site == site && access.wired == Some(link))
                || link
                    .security_witness(api, ctx.world, &player, permissions)
                    .is_none()
            {
                player.action_bar("No permission to open this network device");
                return ItemUseResult::Handled;
            }
            Some(guard)
        }
        None => None,
    };
    let Some(before) = ctx.stack.read() else {
        return ItemUseResult::Handled;
    };
    let Some(after) = wireless_energy::begin(&before, ctx.item, remote) else {
        return ItemUseResult::Handled;
    };
    let active = wireless_energy::active(&after, ctx.item, energy::required());
    if ctx.stack.write(&after) {
        let shown = match root {
            Some(access) if active || opened.monitor() => remote.opening(active, || {
                show_view_scoped(
                    &player,
                    ctx.world,
                    access.site,
                    0,
                    opened,
                    ViewMode::Overview,
                    access.wired,
                )
            }),
            _ => show_inactive_wireless(api, &player, ctx.world, opened),
        };
        if !shown {
            let _ = ctx.stack.write(&before);
        }
    }
    ItemUseResult::Handled
}

/// Return installed Drive disks when mined; Storage Blocks carry their own cell in native loot.
pub(super) fn destroyed(ctx: &PlayerWillDestroy<'_>) {
    if ctx.creative {
        return;
    }
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    let Some(role) = blocks::node(api.content, ctx.state).map(|node| node.role) else {
        return;
    };
    if !matches!(
        role,
        Role::Drive
            | Role::DiskInterface
            | Role::Storage
            | Role::Autocrafter
            | Role::CraftingGrid
            | Role::PatternGrid
            | Role::Destructor
            | Role::Constructor
            | Role::Importer
            | Role::Exporter
            | Role::Wireless
            | Role::SecurityManager
            | Role::NetworkTransmitter
    ) || !current_block(api, ctx.world, ctx.position, role)
    {
        return;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    if role == Role::PatternGrid {
        if api.content.require_replaced().is_ok() {
            return;
        }
        pattern_station::drop_items(api, ctx);
        return;
    }
    if role == Role::SecurityManager {
        security_manager::drop_cards(api, ctx);
        return;
    }
    if role == Role::NetworkTransmitter {
        bridge::drop_card(api, ctx);
        return;
    }
    if role == Role::DiskInterface {
        disk_interface::drop_contents(api, ctx);
        return;
    }
    if role == Role::Constructor {
        constructor::drop_upgrades(api, ctx);
        return;
    }
    if role == Role::CraftingGrid {
        // `preRemoveSideEffects` drops the matrix.
        let Some(before) = ctx.world.entity_snapshot(ctx.position) else {
            return;
        };
        let Some((saved, _)) = matrix::decode(&before.nbt) else {
            return;
        };
        if saved.is_empty() {
            return;
        }
        let Some(bytes) = matrix::replacement(&before, &matrix::Matrix::default()) else {
            return;
        };
        if !ctx.world.compare_entity(ctx.position, &before, &bytes) {
            return;
        }
        // The block is about to go; whatever cannot drop stays saved for recovery.
        let mut kept = matrix::Matrix::default();
        for (cell, item) in kept.items.iter_mut().zip(&saved.items) {
            let Some(item) = item else {
                continue;
            };
            if api
                .stacks
                .spawn(
                    ctx.world,
                    [
                        f64::from(ctx.position.x) + 0.5,
                        f64::from(ctx.position.y) + 0.5,
                        f64::from(ctx.position.z) + 0.5,
                    ],
                    [0.0, 0.05, 0.0],
                    &item.raw,
                )
                .is_none()
            {
                *cell = Some(item.clone());
            }
        }
        if !kept.is_empty()
            && !ctx
                .world
                .entity_snapshot(ctx.position)
                .is_some_and(|cleared| {
                    matrix::replacement(&cleared, &kept).is_some_and(|bytes| {
                        ctx.world.compare_entity(ctx.position, &cleared, &bytes)
                    })
                })
        {
            moddedmc_api::error(
                "refinedstorage: Crafting Grid matrix could not be dropped or kept",
            );
        }
        return;
    }
    if matches!(
        role,
        Role::Destructor | Role::Importer | Role::Exporter | Role::Wireless
    ) {
        // `preRemoveSideEffects` drops the upgrades.
        let mut upgrades = Vec::new();
        let taken = if role == Role::Destructor {
            destructor::update(ctx.world, ctx.position, |config| {
                upgrades = std::mem::take(&mut config.upgrades);
                !upgrades.is_empty()
            })
        } else if role == Role::Wireless {
            wireless::update(ctx.world, ctx.position, |transmitter| {
                upgrades = std::mem::take(&mut transmitter.upgrades);
                !upgrades.is_empty()
            })
        } else {
            transfer::update(ctx.world, ctx.position, role == Role::Exporter, |port| {
                upgrades = std::mem::take(&mut port.upgrades);
                !upgrades.is_empty()
            })
        };
        if !taken {
            return;
        }
        for item in upgrades {
            let dropped = api.stacks.spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.5,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &item.raw,
            );
            if dropped.is_none() {
                moddedmc_api::error("refinedstorage: upgrade could not be dropped");
            }
        }
        return;
    }
    if role == Role::Autocrafter {
        // Like the source, breaking drops the patterns and upgrades; its tasks
        // go with it.
        let Some((patterns, upgrades)) = autocrafting::update(ctx.world, ctx.position, |state| {
            if state.patterns.is_empty() && state.upgrades.is_empty() {
                return None;
            }
            state.pattern_slots.clear();
            Some((
                std::mem::take(&mut state.patterns),
                std::mem::take(&mut state.upgrades),
            ))
        }) else {
            return;
        };
        for upgrade in upgrades {
            let dropped = api.stacks.spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.5,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &upgrade.raw,
            );
            if dropped.is_none() {
                moddedmc_api::error("refinedstorage: upgrade could not be dropped");
            }
        }
        for pattern in patterns {
            let bytes = pattern.bytes();
            if api
                .stacks
                .spawn(
                    ctx.world,
                    [
                        f64::from(ctx.position.x) + 0.5,
                        f64::from(ctx.position.y) + 0.7,
                        f64::from(ctx.position.z) + 0.5,
                    ],
                    [0.0, 0.05, 0.0],
                    bytes,
                )
                .is_none()
            {
                // The block is about to be removed by vanilla. Preserve the
                // original saved state for any external recovery system even
                // though this callback cannot veto the break.
                if autocrafting::update(ctx.world, ctx.position, |state| {
                    state.install(pattern).then_some(())
                })
                .is_none()
                {
                    moddedmc_api::error(
                        "refinedstorage: Autocrafter Pattern could not be restored after failed break drop",
                    );
                }
            }
        }
        return;
    }
    if role == Role::Storage {
        // The native block loot holds the cell. Never grant an additional filled disk.
        return;
    }
    for index in 0..disk::DRIVE_SLOTS {
        let Some(disk) = disk::update(ctx.world, ctx.position, |drive| drive.eject(index)) else {
            continue;
        };
        let Some(encoded) = disk.item() else {
            moddedmc_api::error("refinedstorage: disk content could not be encoded on break");
            if disk::update(ctx.world, ctx.position, |drive| {
                if !drive.disks.get(index).is_some_and(Option::is_none) {
                    return None;
                }
                drive.disks[index] = Some(disk);
                Some(())
            })
            .is_none()
            {
                moddedmc_api::error("refinedstorage: failed to restore unencoded break disk");
            }
            continue;
        };
        if api
            .stacks
            .spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.7,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &encoded,
            )
            .is_none()
            && disk::update(ctx.world, ctx.position, |drive| {
                if !drive.disks.get(index).is_some_and(Option::is_none) {
                    return None;
                }
                drive.disks[index] = Some(disk);
                Some(())
            })
            .is_none()
        {
            moddedmc_api::error("refinedstorage: could not restore disk after failed break drop");
        }
    }
}

pub(super) fn use_pre_block(ctx: &mut interaction::UseOnBlock<'_>) -> interaction::UseResult {
    let portable = portable_grid::use_on(ctx);
    if !matches!(portable, interaction::UseResult::Pass) {
        return portable;
    }
    let wrench_result = wrench::use_on(ctx);
    if !matches!(wrench_result, interaction::UseResult::Pass) {
        return wrench_result;
    }
    if ctx.item == bridge::CARD {
        bridge::use_on(ctx)
    } else {
        configuration_card::use_on(ctx)
    }
}

pub(super) fn use_immediate_item(ctx: &mut interaction::UseItem<'_>) -> interaction::UseResult {
    if portable_grid::is_item(ctx.item) {
        portable_grid::use_item(ctx)
    } else if ctx.item == regulator::ID {
        regulator::use_item(ctx)
    } else if security_card::is_card(ctx.item) {
        security_card::use_item(ctx)
    } else if ctx.item == bridge::CARD {
        bridge::use_item(ctx)
    } else {
        configuration_card::use_item(ctx)
    }
}
