//! Menu-action dispatch and deferred controls.
use super::*;

pub(super) fn action(ctx: Action<'_>) {
    apply_action(ctx, false);
}

pub(super) fn apply_action(ctx: Action<'_>, serial: bool) {
    let Some(api) = RUNTIME.get().copied() else {
        return;
    };
    if grid_search::catalogue::action(api, &ctx) {
        return;
    }
    if security_card::action(api, &ctx) {
        return;
    }
    if regulator::action(api, &ctx) {
        return;
    }
    let Some(session) = SESSIONS
        .lock()
        .ok()
        .and_then(|all| all.get(&ctx.inventory).cloned())
    else {
        return;
    };
    if !session.can_interact(api, ctx.world, &ctx.player) {
        return;
    }
    if !serial
        && (session.grid.as_ref().is_some_and(|grid| grid.serial)
            || (session.role == Role::CraftingGrid
                && matches!(ctx.tag, CRAFT_RECIPE | CRAFT_STACK | CLEAR_PATTERN)
                && grid_transfer::linked_sided_action(api, ctx.world, &session)))
    {
        grid_search::deferred::action(&ctx, session.site);
        return;
    }
    let Ok(_guard) = OPERATIONS.lock() else {
        return;
    };
    let protected_monitor = session
        .wired_grid
        .is_some_and(bridge::WiredGrid::secured_monitor);
    if !secured_monitor_permissions(api, ctx.world, &ctx.player, session.wired_grid).map_or_else(
        || security_manager::can_open(api, ctx.world, session.site, session.block, &ctx.player),
        |allowed| allowed && session.monitor_route_matches(api, ctx.world, &ctx.player),
    ) {
        ctx.player
            .action_bar("No permission to open this network device");
        return;
    }
    if !protected_monitor
        && (session.role == Role::Monitor || session.request.is_some())
        && !security_manager::allowed(
            api,
            ctx.world,
            session.site,
            &ctx.player,
            security_manager::Permission::Autocrafting,
        )
    {
        ctx.player
            .action_bar("No permission for network autocrafting");
        return;
    }
    let Some(snapshot) = ctx.world.entity_snapshot(session.site) else {
        return;
    };
    if !blocks::same_view_state(api.content, session.state, snapshot.state)
        || snapshot.incarnation != session.incarnation
        || !same_view(session.block, &session.snapshot, &snapshot.nbt)
        || !current_block(api, ctx.world, session.site, session.block)
    {
        return;
    }
    if matches!(
        session.role,
        Role::Grid | Role::CraftingGrid | Role::PatternGrid | Role::Monitor
    ) && with_item_grid_network(
        api,
        ctx.world,
        session.site,
        session.wired_grid,
        session.grid.as_ref().and_then(grid_search::Grid::relay),
        |source, net| {
            Some(
                (session.wired_grid.is_none()
                    && session
                        .grid
                        .as_ref()
                        .and_then(grid_search::Grid::relay)
                        .is_none())
                    || security_manager::allowed(
                        api,
                        source,
                        net.controller,
                        &ctx.player,
                        security_manager::Permission::Open,
                    ) && (!protected_monitor
                        || security_manager::allowed(
                            api,
                            source,
                            net.controller,
                            &ctx.player,
                            security_manager::Permission::Autocrafting,
                        )),
            )
        },
    ) != Some(true)
    {
        return;
    }
    if ctx.tag == fluid_storage::OPEN
        && session.deposit.is_none()
        && session.request.is_none()
        && (matches!(session.role, Role::Grid | Role::CraftingGrid)
            || (session.role == Role::Controller
                && session.opened.wireless()
                && session.wired_grid.is_none_or(|link| {
                    fluid_storage::charged_receiver_available(session.opened, Some(link))
                })))
    {
        let query = session.grid.as_ref().map_or("", |grid| grid.query.as_str());
        fluid_storage::show(
            api,
            &ctx,
            session.site,
            session.opened,
            session.wired_grid,
            query,
        );
        return;
    }
    if session.station {
        pattern_station::action(api, &ctx, &session, &snapshot);
        return;
    }
    if ctx.tag == pattern_station::OPEN
        && session.role == Role::PatternGrid
        && session.grid.is_some()
    {
        show_view(
            &ctx.player,
            ctx.world,
            session.site,
            0,
            session.opened,
            ViewMode::PatternStation,
        );
        return;
    }
    if let Some(edit) = session.priority_edit {
        edit.action(api, &ctx, &session);
        return;
    }
    if let Some(slot) = session.processing_amount {
        slot.action(api, &ctx, &session);
        return;
    }
    if let Some(inventory) = &session.deposit {
        if ctx.tag == WIRELESS_DEPOSIT_BACK {
            let _ = show(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
            );
            return;
        }
        let Some(slot) = ctx
            .tag
            .checked_sub(WIRELESS_DEPOSIT_SLOT)
            .and_then(|slot| u32::try_from(slot).ok())
            .filter(|slot| *slot < 36)
        else {
            return;
        };
        let Some(item) = inventory.get(slot as usize).and_then(Option::as_ref) else {
            return;
        };
        let Ok(net) = graph(api, ctx.world, session.site) else {
            return;
        };
        if !security_manager::allowed(
            api,
            ctx.world,
            session.site,
            &ctx.player,
            security_manager::Permission::Insert,
        ) {
            ctx.player.action_bar("No permission to insert resources");
            return;
        }
        let Some(charge) = session.opened.charge(
            &ctx.player,
            &session.dimension,
            session.site,
            wireless_energy::Cost::Insert,
        ) else {
            return;
        };
        if fluid_storage::from_bucket(item).is_some()
            && let Some(targets) = fluid_storage::BucketTargets::network(api, ctx.world, &net, true)
            && targets.has_capacity(ctx.world)
        {
            let moved = ctx
                .player
                .with_entity_context(|_, entity| {
                    fluid_storage::deposit_bucket_charged(
                        api,
                        ctx.world,
                        entity,
                        slot,
                        item,
                        &targets,
                        ctx.player.name(),
                        Some(&charge),
                    )
                })
                .unwrap_or(false);
            ctx.player.action_bar(if moved {
                "Stored 1000 mB in fluid storage"
            } else {
                "Fluid storage cannot accept a whole bucket"
            });
            let _ = show_view(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::Deposit,
            );
            return;
        }
        let (accepted, voided) = ctx
            .player
            .with_entity_context(|_, entity| {
                let Some(mut debit) =
                    player_storage::HeldDebit::from_slot(entity, ctx.world, slot, item, charge)
                else {
                    return (0, 0);
                };
                network_insert_debit(api, ctx.world, &net, item, ctx.player.name(), &mut debit)
            })
            .unwrap_or((0, 0));
        ctx.player
            .action_bar(&format!("Deposited {accepted} items ({voided} voided)"));
        let _ = show_view(
            &ctx.player,
            ctx.world,
            session.site,
            session.page,
            session.opened,
            ViewMode::Deposit,
        );
        return;
    }
    if ctx.tag == WIRELESS_DEPOSIT
        && session.opened.wireless()
        && !session.opened.monitor()
        && session.request.is_none()
    {
        let _ = show_view(
            &ctx.player,
            ctx.world,
            session.site,
            session.page,
            session.opened,
            ViewMode::Deposit,
        );
        return;
    }
    if let Some((resource, amount)) = &session.request {
        if session.role == Role::StorageMonitor
            && !storage_monitor::request_enabled(ctx.world, session.site, resource)
        {
            return;
        }
        let mut browser = session.preview_browser;
        if ctx.tag == request::MAX && !browser.admit_max(std::time::Instant::now()) {
            ctx.player
                .action_bar("Max is available once every five seconds");
            return;
        }
        if ctx.tag == request::START {
            let result = request::with_owner(
                api,
                ctx.world,
                session.site,
                &ctx.player,
                session.wired_grid,
                session.opened,
                |source, at, admitted| {
                    let units = amount.planning_units(resource.item().is_none());
                    Some(if let Some(orders) = admitted {
                        request::start_wireless(
                            api,
                            source,
                            orders,
                            resource.clone(),
                            units,
                            || {
                                session.wired_grid.is_some_and(|link| {
                                    request::wireless_session_current(
                                        api,
                                        ctx.world,
                                        session.site,
                                        &ctx.player,
                                        link,
                                        session.opened,
                                    )
                                }) && request::order_permissions(api, source, at, &ctx.player)
                                    && orders.still_current(api, ctx.world, source)
                            },
                        )
                    } else {
                        request::start_resource(api, source, at, resource.clone(), units)
                    })
                },
            )
            .unwrap_or(Err("Autocrafter unavailable"));
            match result {
                Ok(()) => {
                    ctx.player.action_bar("Autocrafting task started");
                    if session.role != Role::StorageMonitor
                        && matches!(resource, autocrafting::Resource::Fluid(_))
                    {
                        fluid_storage::show(
                            api,
                            &ctx,
                            session.site,
                            session.opened,
                            session.wired_grid,
                            "",
                        );
                    } else if session.wired_grid.is_some_and(bridge::WiredGrid::wireless) {
                        let _ = show_view_scoped(
                            &ctx.player,
                            ctx.world,
                            session.site,
                            session.page,
                            session.opened,
                            ViewMode::Overview,
                            session.wired_grid,
                        );
                    } else {
                        let _ = show(
                            &ctx.player,
                            ctx.world,
                            session.site,
                            session.page,
                            session.opened,
                        );
                    }
                }
                Err(reason) => ctx.player.action_bar(reason),
            }
        } else if let Some(browser) = session.preview_browser.navigate(ctx.tag) {
            let _ = show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::ExactRequest(resource.clone(), *amount, browser),
                session.wired_grid,
            );
        } else if let Some(amount) = request::with_owner(
            api,
            ctx.world,
            session.site,
            &ctx.player,
            session.wired_grid,
            session.opened,
            |source, at, admitted| {
                request::amount(api, source, (at, admitted), resource, *amount, ctx.tag)
            },
        ) {
            let _ = show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                session.opened,
                ViewMode::ExactRequest(resource.clone(), amount, browser),
                session.wired_grid,
            );
        }
        return;
    }
    match session.role {
        Role::AutocrafterManager => manager::select(&session, &ctx),
        Role::Interface => {
            let _ = interface::menu::action(api, &ctx, &session);
        }
        Role::Relay => {
            if relay::action(&ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Constructor => {
            if constructor::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::NetworkTransmitter => {
            if bridge::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::NetworkReceiver => {}
        Role::DiskInterface => {
            if disk_interface::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::SecurityManager => {
            if security_manager::menu_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Monitor => {
            if !monitor::action_slot(ctx.tag)
                .and_then(|slot| session.shown.get(slot))
                .is_some_and(Option::is_some)
            {
                return;
            }
            let page = match ctx.tag {
                monitor::PREVIOUS => session.page.saturating_sub(1),
                monitor::NEXT => session.page + 1,
                monitor::ITEMS_PREVIOUS | monitor::ITEMS_NEXT => {
                    monitor::move_items(
                        ctx.player.name(),
                        &session.tasks,
                        ctx.tag == monitor::ITEMS_NEXT,
                    );
                    session.page
                }
                monitor::CANCEL | monitor::CANCEL_ALL if session.wired_grid.is_some() => {
                    if !monitor::pay_receiver_cancel(api, &ctx, &session) {
                        return;
                    }
                    session.page
                }
                monitor::CANCEL => {
                    let active =
                        monitor::listed(api, ctx.world, (session.site, session.wired_grid));
                    if let Some(current) = session
                        .monitor_selected
                        .filter(|current| active.contains(current))
                    {
                        let charge = session.opened.charge(
                            &ctx.player,
                            &session.dimension,
                            session.site,
                            wireless_energy::Cost::Cancel,
                        );
                        if !session.opened.wireless() || charge.is_some() {
                            monitor::cancel(
                                api,
                                &ctx.player,
                                ctx.world,
                                (session.site, &snapshot),
                                &[current],
                                charge.as_ref(),
                            );
                        }
                    }
                    session.page
                }
                monitor::CANCEL_ALL => {
                    let all = monitor::listed(api, ctx.world, (session.site, session.wired_grid));
                    let charge = session.opened.charge(
                        &ctx.player,
                        &session.dimension,
                        session.site,
                        wireless_energy::Cost::CancelAll,
                    );
                    if !session.opened.wireless() || charge.is_some() {
                        monitor::cancel(
                            api,
                            &ctx.player,
                            ctx.world,
                            (session.site, &snapshot),
                            &all,
                            charge.as_ref(),
                        );
                    }
                    session.page
                }
                tag => {
                    let Some(index) = tag
                        .checked_sub(monitor::TASK)
                        .and_then(|slot| usize::try_from(slot).ok())
                        .filter(|slot| *slot < monitor::TASKS_PER_PAGE)
                        .map(|slot| session.page * monitor::TASKS_PER_PAGE + slot)
                    else {
                        return;
                    };
                    let Some(target) = session.tasks.get(index) else {
                        return;
                    };
                    if !monitor::listed(api, ctx.world, (session.site, session.wired_grid))
                        .contains(target)
                    {
                        return;
                    }
                    monitor::select(ctx.player.name(), target.1);
                    session.page
                }
            };
            let _ = show_view_scoped(
                &ctx.player,
                ctx.world,
                session.site,
                page,
                session.opened,
                ViewMode::Overview,
                session.wired_grid,
            );
        }
        Role::Drive | Role::Storage => {
            if storage_action(api, &ctx, session.site) {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                return;
            }
            if session.role == Role::Storage {
                return;
            }
            let Some(index) = ctx
                .tag
                .checked_sub(EJECT_DISK)
                .and_then(|index| usize::try_from(index).ok())
            else {
                return;
            };
            if index >= disk::DRIVE_SLOTS {
                return;
            }
            let Some((snapshot, replacement, disk)) =
                disk::prepare_update(ctx.world, session.site, |storage| storage.eject(index))
            else {
                return;
            };
            let Some(item) = disk.item() else {
                moddedmc_api::error("refinedstorage: could not encode ejected storage disk");
                return;
            };
            if !player_storage::receive(
                api,
                &ctx.player,
                ctx.world,
                session.site,
                &snapshot,
                &replacement,
                &item,
            ) {
                ctx.player
                    .action_bar("Disk delivery unavailable; storage unchanged");
                return;
            }
            ctx.player
                .action_bar("Storage disk ejected with its full contents");
            let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
        }
        Role::Grid | Role::CraftingGrid | Role::PatternGrid | Role::Controller => {
            let reopen = |page| {
                let query = session.grid.as_ref().map_or("", |grid| grid.query.as_str());
                show_view(
                    &ctx.player,
                    ctx.world,
                    session.site,
                    page,
                    session.opened,
                    if session.role == Role::PatternGrid
                        && pattern_type(ctx.world, session.site)
                            == Some(special::PatternType::Processing)
                    {
                        ViewMode::PatternWindow(
                            query,
                            session.processing_row,
                            (session.grid.is_some() && pattern_sample(ctx.tag))
                                .then_some(ctx.inventory),
                        )
                    } else if session.role == Role::PatternGrid
                        && session.grid.is_some()
                        && pattern_sample(ctx.tag)
                    {
                        ViewMode::PatternEdit(query, ctx.inventory)
                    } else {
                        ViewMode::GridSearch(query)
                    },
                );
            };
            if matches!(ctx.tag, PREVIOUS | NEXT) {
                let slot = if ctx.tag == PREVIOUS { 45 } else { 53 };
                if session.shown.get(slot).is_none_or(Option::is_none) {
                    return;
                }
                let page = if ctx.tag == PREVIOUS {
                    session.page.saturating_sub(1)
                } else {
                    session.page + 1
                };
                reopen(page);
                return;
            }
            if grid_preferences::toggle(ctx.world, &ctx.player, ctx.tag) {
                reopen(0);
                return;
            }
            if session.role == Role::PatternGrid {
                if matches!(ctx.tag, PROCESSING_ROW_UP | PROCESSING_ROW_DOWN) {
                    let Some(grid) = &session.grid else { return };
                    let previous = ctx.tag == PROCESSING_ROW_UP;
                    let button = if previous { 42 } else { 43 };
                    if session.shown.get(button).is_none_or(Option::is_none)
                        || pattern_type(ctx.world, session.site)
                            != Some(special::PatternType::Processing)
                    {
                        return;
                    }
                    let row = if previous {
                        session.processing_row.saturating_sub(1)
                    } else {
                        session.processing_row + 1
                    };
                    show_view(
                        &ctx.player,
                        ctx.world,
                        session.site,
                        session.page,
                        session.opened,
                        ViewMode::PatternWindow(&grid.query, row, Some(ctx.inventory)),
                    );
                    return;
                }
                let changed = match ctx.tag {
                    PATTERN_FUZZY => {
                        pattern_type(ctx.world, session.site)
                            == Some(special::PatternType::Crafting)
                            && craft::update(ctx.world, session.site, |pattern| {
                                pattern.fuzzy = !pattern.fuzzy;
                                true
                            })
                    }
                    PROCESSING_TOGGLE_MODE => cycle_pattern_type(ctx.world, session.site),
                    PATTERN_EDITOR_CLEAR => special::update(ctx.world, session.site, |editor| {
                        editor.clear();
                        true
                    }),
                    STONECUTTER_INPUT => cursor_ghost(&api, &ctx).is_some_and(|held| {
                        special::update(ctx.world, session.site, |editor| {
                            editor.set_stonecutter_input(held.as_ref())
                        })
                    }),
                    tag if (SMITHING_INPUT..PATTERN_EDITOR_CLEAR).contains(&tag) => {
                        cursor_ghost(&api, &ctx).is_some_and(|held| {
                            special::update(ctx.world, session.site, |editor| {
                                editor.set_smithing((tag - SMITHING_INPUT) as usize, held.as_ref())
                            })
                        })
                    }
                    tag if (STONECUTTER_OUTPUT
                        ..STONECUTTER_OUTPUT + u64::from(special::STONECUTTER_RESULTS))
                        .contains(&tag) =>
                    {
                        special::update(ctx.world, session.site, |editor| {
                            let Some(result) = editor
                                .stonecutter_input
                                .as_ref()
                                .and_then(|input| stonecutter_results(api, ctx.world, input))
                                .and_then(|results| {
                                    results.into_iter().nth((tag - STONECUTTER_OUTPUT) as usize)
                                })
                            else {
                                return false;
                            };
                            editor.stonecutter_output = Some(result);
                            true
                        })
                    }
                    PROCESSING_SAMPLE_TYPE => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.sample_fluid = !editor.sample_fluid;
                            Some(())
                        },
                    )
                    .is_some(),
                    PROCESSING_ALTERNATIVES => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.select_next();
                            Some(())
                        },
                    )
                    .is_some(),
                    tag if (PROCESSING_ALTERNATIVE
                        ..PROCESSING_ALTERNATIVE + ALTERNATIVE_SLOTS as u64)
                        .contains(&tag) =>
                    {
                        processing::update_shown_editor(
                            ctx.world,
                            session.site,
                            &snapshot,
                            |editor| {
                                let input =
                                    editor.pattern.inputs[editor.selected?].as_ref()?.item()?;
                                let tag = alternative_tags(api, input)
                                    .into_iter()
                                    .nth((tag - PROCESSING_ALTERNATIVE) as usize)?;
                                editor.toggle_alternative(&tag).then_some(())
                            },
                        )
                        .is_some()
                    }
                    PROCESSING_CLEAR_INPUTS => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.clear_inputs();
                            Some(())
                        },
                    )
                    .is_some(),
                    PROCESSING_CLEAR_OUTPUTS => processing::update_shown_editor(
                        ctx.world,
                        session.site,
                        &snapshot,
                        |editor| {
                            editor.clear_outputs();
                            Some(())
                        },
                    )
                    .is_some(),
                    tag if (PROCESSING_INPUT_SELECT..PROCESSING_OUTPUT_SELECT + 9)
                        .contains(&tag) =>
                    {
                        let output = tag >= PROCESSING_OUTPUT_SELECT;
                        let index = (tag
                            - if output {
                                PROCESSING_OUTPUT_SELECT
                            } else {
                                PROCESSING_INPUT_SELECT
                            }) as usize
                            + session.processing_row * 3;
                        cursor_ghost(&api, &ctx).is_some_and(|held| {
                            let slot = processing::AmountSlot::new(output, index)
                                .at_row(session.processing_row);
                            if held.is_none() && !ctx.quick_move && slot.populated(&snapshot.nbt) {
                                show_view(
                                    &ctx.player,
                                    ctx.world,
                                    session.site,
                                    session.page,
                                    session.opened,
                                    ViewMode::ProcessingAmount(slot),
                                );
                                return false;
                            }
                            processing::update_shown_editor(
                                ctx.world,
                                session.site,
                                &snapshot,
                                |editor| editor.set(output, index, held.as_ref()).then_some(()),
                            )
                            .is_some()
                        })
                    }
                    _ => false,
                };
                if changed {
                    reopen(session.page);
                    return;
                }
            }
            if session.role == Role::CraftingGrid
                && matches!(
                    ctx.tag,
                    CRAFT_RECIPE | CRAFT_STACK | CLEAR_PATTERN | CYCLE_RECIPE | CLEAR_TO_INVENTORY
                )
            {
                let changed = match ctx.tag {
                    CLEAR_PATTERN => grid_transfer::clear(api, ctx.world, &session, &ctx.player),
                    CLEAR_TO_INVENTORY => {
                        matrix_menu::clear_to_inventory(api, ctx.world, session.site, &ctx.player)
                    }
                    CYCLE_RECIPE => {
                        matrix::load(ctx.world, session.site).is_some_and(|(_, pattern)| {
                            matching_recipes(api.crafting, ctx.world, &pattern).is_some_and(
                                |choices| {
                                    craft::update(ctx.world, session.site, |saved| {
                                        saved.cycle_recipe(&choices)
                                    })
                                },
                            )
                        })
                    }
                    _ => grid_transfer::craft(api, &ctx, &session, snapshot),
                };
                if changed {
                    matrix_menu::refresh(
                        api,
                        ctx.world,
                        &session.dimension,
                        session.site,
                        matches!(ctx.tag, CRAFT_RECIPE | CRAFT_STACK | CLEAR_PATTERN),
                    );
                }
                return;
            }
            if session.role == Role::PatternGrid
                && (PATTERN_SELECT..PATTERN_SELECT + 9).contains(&ctx.tag)
            {
                let index = (ctx.tag - PATTERN_SELECT) as usize;
                if cursor_ghost(&api, &ctx).is_some_and(|held| {
                    craft::update(ctx.world, session.site, |pattern| {
                        pattern.set(index, held.as_ref())
                    })
                }) {
                    reopen(session.page);
                }
                return;
            }
            if session.role == Role::PatternGrid && ctx.tag == CYCLE_RECIPE {
                let Some(pattern) = craft::load(ctx.world, session.site) else {
                    return;
                };
                let Some(choices) = matching_recipes(api.crafting, ctx.world, &pattern) else {
                    return;
                };
                if craft::update(ctx.world, session.site, |saved| {
                    saved.cycle_recipe(&choices)
                }) {
                    reopen(session.page);
                }
                return;
            }
            if session.role == Role::PatternGrid
                && ctx.tag == CLEAR_PATTERN
                && craft::update(ctx.world, session.site, |pattern| {
                    pattern.clear();
                    true
                })
            {
                reopen(session.page);
            }
        }
        Role::Autocrafter => {
            if (AUTO_REMOVE_UPGRADE
                ..AUTO_REMOVE_UPGRADE + u64::from(autocrafting::MAX_SPEED_UPGRADES))
                .contains(&ctx.tag)
            {
                let index = (ctx.tag - AUTO_REMOVE_UPGRADE) as usize;
                let removed = autocrafting::prepare_update(ctx.world, session.site, |state| {
                    (index < state.upgrades.len()).then(|| state.upgrades.remove(index))
                });
                if let Some((snapshot, replacement, upgrade)) = removed {
                    if !player_storage::receive(
                        api,
                        &ctx.player,
                        ctx.world,
                        session.site,
                        &snapshot,
                        &replacement,
                        &upgrade.raw,
                    ) {
                        ctx.player
                            .action_bar("Upgrade delivery unavailable; Autocrafter unchanged");
                        return;
                    }
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                }
            } else if ctx.tag == provider_priority::OPEN {
                if let Some(edit) = provider_priority::Edit::read(&snapshot.nbt) {
                    edit.show(&ctx.player, ctx.world, session.site);
                }
            } else if matches!(ctx.tag, AUTO_POWER | AUTO_LOCK_MODE | AUTO_MANAGER_VISIBLE) {
                if ctx.tag == AUTO_LOCK_MODE
                    && chaining_root(api, ctx.world, session.site) != Some(session.site)
                {
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                    return;
                }
                if autocrafting::update(ctx.world, session.site, |state| {
                    if ctx.tag == AUTO_POWER {
                        state.redstone = state.redstone.next();
                    } else if ctx.tag == AUTO_MANAGER_VISIBLE {
                        state.hidden_from_manager = !state.hidden_from_manager;
                    } else {
                        state.set_lock_mode(state.lock_mode.toggle());
                    }
                    Some(())
                })
                .is_some()
                {
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                }
            } else if (AUTO_QUEUE..AUTO_QUEUE + 9).contains(&ctx.tag) {
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    session.site,
                    &ctx.player,
                    security_manager::Permission::Autocrafting,
                ) {
                    ctx.player
                        .action_bar("No permission for network autocrafting");
                    return;
                }
                let index = (ctx.tag - AUTO_QUEUE) as usize;
                match request_autocraft(api, ctx.world, session.site, index) {
                    Ok(()) => {
                        ctx.player.action_bar("Autocrafting task started");
                        let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                    }
                    Err(reason) => ctx.player.action_bar(reason),
                }
            } else if (AUTO_DEQUEUE..AUTO_DEQUEUE + 9).contains(&ctx.tag) {
                if !security_manager::allowed(
                    api,
                    ctx.world,
                    session.site,
                    &ctx.player,
                    security_manager::Permission::Autocrafting,
                ) {
                    ctx.player
                        .action_bar("No permission for network autocrafting");
                    return;
                }
                let index = (ctx.tag - AUTO_DEQUEUE) as usize;
                if autocrafting::update(ctx.world, session.site, |state| {
                    let (result, _) = state.patterns.get(index)?.result_resource()?;
                    state.cancel_newest(&result).then_some(())
                })
                .is_some()
                {
                    ctx.player.action_bar("Autocrafting task cancelled");
                    let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                }
            } else if (AUTO_EJECT..AUTO_EJECT + 9).contains(&ctx.tag) {
                let index = (ctx.tag - AUTO_EJECT) as usize;
                let Some(pattern) = autocrafting::load(ctx.world, session.site)
                    .and_then(|state| state.patterns.get(index).cloned())
                else {
                    return;
                };
                let saved_item = pattern.bytes();
                let removed = autocrafting::prepare_update(ctx.world, session.site, |state| {
                    if !state.patterns.get(index)?.same(&pattern) {
                        return None;
                    }
                    state.eject(index)
                });
                let Some((snapshot, replacement, _)) = removed else {
                    return;
                };
                if !player_storage::receive(
                    api,
                    &ctx.player,
                    ctx.world,
                    session.site,
                    &snapshot,
                    &replacement,
                    saved_item,
                ) {
                    ctx.player
                        .action_bar("Pattern delivery unavailable; Autocrafter unchanged");
                    return;
                }
                ctx.player.action_bar("Installed Pattern returned");
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Importer | Role::Exporter => {
            let exporter = session.role == Role::Exporter;
            let changed = match ctx.tag {
                tag if (REMOVE_UPGRADE..REMOVE_UPGRADE + 4).contains(&tag) => {
                    let index = (tag - REMOVE_UPGRADE) as usize;
                    let prepared = transfer::prepare(ctx.world, session.site, exporter, |port| {
                        (index < port.upgrades.len()).then(|| port.upgrades.remove(index))
                    });
                    if let Some((snapshot, replacement, upgrade)) = prepared {
                        if player_storage::receive(
                            api,
                            &ctx.player,
                            ctx.world,
                            session.site,
                            &snapshot,
                            &replacement,
                            &upgrade.raw,
                        ) {
                            true
                        } else {
                            ctx.player
                                .action_bar("Upgrade delivery unavailable; port unchanged");
                            false
                        }
                    } else {
                        false
                    }
                }
                PORT_TOGGLE => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.allowlist = !port.allowlist;
                    true
                }),
                PORT_POWER => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.redstone = port.redstone.next();
                    true
                }),
                PORT_FUZZY => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.fuzzy = !port.fuzzy;
                    true
                }),
                PORT_SCHEDULE if exporter => {
                    transfer::update(ctx.world, session.site, true, |port| {
                        port.scheduling = port.scheduling.next();
                        port.index = 0;
                        true
                    })
                }
                PORT_CLEAR => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.clear_filters()
                }),
                PORT_RESOURCE => transfer::update(ctx.world, session.site, exporter, |port| {
                    port.fluid_edit = !port.fluid_edit;
                    true
                }),
                tag if (REMOVE_FILTER..REMOVE_FILTER + transfer::FILTER_SLOTS as u64)
                    .contains(&tag) =>
                {
                    cursor_ghost(&api, &ctx).is_some_and(|held| {
                        transfer::update(ctx.world, session.site, exporter, |port| {
                            port.set_filter((tag - REMOVE_FILTER) as usize, held.as_ref())
                        })
                    })
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::StorageMonitor => {
            let changed = match ctx.tag {
                storage_monitor::WITHDRAW_STACK | storage_monitor::WITHDRAW_ONE => {
                    let fluid =
                        storage_monitor::extract_fluid(api, ctx.world, session.site, &ctx.player);
                    let is_fluid = fluid.is_some();
                    let withdrawal = fluid.unwrap_or_else(|| {
                        storage_monitor::extract(
                            api,
                            ctx.world,
                            session.site,
                            &ctx.player,
                            ctx.tag == storage_monitor::WITHDRAW_STACK,
                        )
                    });
                    match withdrawal {
                        storage_monitor::Withdrawal::Unchanged => false,
                        storage_monitor::Withdrawal::Moved(moved) => {
                            if is_fluid {
                                ctx.player
                                    .action_bar("Extracted 1000 mB from fluid storage");
                            } else {
                                ctx.player.action_bar(&format!("Extracted {moved} items"));
                            }
                            true
                        }
                        storage_monitor::Withdrawal::Request(resource, amount) => {
                            let _ = show_view(
                                &ctx.player,
                                ctx.world,
                                session.site,
                                0,
                                session.opened,
                                ViewMode::Request(resource, amount),
                            );
                            return;
                        }
                    }
                }
                storage_monitor::REDSTONE => {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.redstone = config.redstone.next();
                        true
                    })
                }
                storage_monitor::FUZZY => {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.fuzzy = !config.fuzzy;
                        true
                    })
                }
                storage_monitor::RESOURCE_TYPE => {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.fluid_edit = !config.fluid_edit;
                        true
                    })
                }
                REMOVE_FILTER => cursor_ghost(&api, &ctx).is_some_and(|held| {
                    storage_monitor::update(ctx.world, session.site, |config| {
                        config.set_filter(held.as_ref())
                    })
                }),
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Detector => {
            let changed = match ctx.tag {
                DETECTOR_MODE => detector::update(ctx.world, session.site, |config| {
                    config.mode = config.mode.next();
                    true
                }),
                DETECTOR_FUZZY => detector::update(ctx.world, session.site, |config| {
                    config.fuzzy = !config.fuzzy;
                    true
                }),
                DETECTOR_RESOURCE => detector::update(ctx.world, session.site, |config| {
                    config.fluid_edit = !config.fluid_edit;
                    true
                }),
                REMOVE_FILTER => cursor_ghost(&api, &ctx).is_some_and(|held| {
                    detector::update(ctx.world, session.site, |config| match held.as_ref() {
                        Some(item) => config.set_filter(item),
                        None => config.clear_filter(),
                    })
                }),
                tag if (DETECTOR_STEP..DETECTOR_STEP + detector::STEPS.len() as u64)
                    .contains(&tag) =>
                {
                    let step = detector::STEPS[(tag - DETECTOR_STEP) as usize];
                    detector::update(ctx.world, session.site, |config| config.step(step))
                }
                tag if (DETECTOR_DECIMAL_STEP
                    ..DETECTOR_DECIMAL_STEP + detector::DECIMAL_STEPS.len() as u64)
                    .contains(&tag) =>
                {
                    let step = detector::DECIMAL_STEPS[(tag - DETECTOR_DECIMAL_STEP) as usize];
                    detector::update(ctx.world, session.site, |config| config.decimal_step(step))
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Destructor => {
            let changed = match ctx.tag {
                PORT_TOGGLE => destructor::update(ctx.world, session.site, |config| {
                    config.allowlist = !config.allowlist;
                    true
                }),
                DESTRUCTOR_PICKUP => destructor::update(ctx.world, session.site, |config| {
                    config.pickup = !config.pickup;
                    true
                }),
                DESTRUCTOR_RESOURCE => destructor::update(ctx.world, session.site, |config| {
                    config.fluid_edit = !config.fluid_edit;
                    true
                }),
                PORT_POWER => destructor::update(ctx.world, session.site, |config| {
                    config.redstone = config.redstone.next();
                    true
                }),
                PORT_CLEAR => destructor::update(
                    ctx.world,
                    session.site,
                    destructor::Destructor::clear_filters,
                ),
                tag if (REMOVE_FILTER..REMOVE_FILTER + destructor::FILTER_SLOTS as u64)
                    .contains(&tag) =>
                {
                    cursor_ghost(&api, &ctx).is_some_and(|held| {
                        destructor::update(ctx.world, session.site, |config| {
                            config.set_ghost(
                                (tag - REMOVE_FILTER) as usize,
                                held.as_ref(),
                                Some(api.fluid_registration),
                            )
                        })
                    })
                }
                tag if (REMOVE_UPGRADE..REMOVE_UPGRADE + destructor::UPGRADE_SLOTS as u64)
                    .contains(&tag) =>
                {
                    let prepared = settings::prepare::<destructor::Destructor, _>(
                        ctx.world,
                        session.site,
                        |config| {
                            let index = (tag - REMOVE_UPGRADE) as usize;
                            (index < config.upgrades.len()).then(|| config.upgrades.remove(index))
                        },
                    );
                    if let Some((snapshot, replacement, upgrade)) = prepared {
                        if player_storage::receive(
                            api,
                            &ctx.player,
                            ctx.world,
                            session.site,
                            &snapshot,
                            &replacement,
                            &upgrade.raw,
                        ) {
                            true
                        } else {
                            ctx.player
                                .action_bar("Upgrade delivery unavailable; Destructor unchanged");
                            false
                        }
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        Role::Wireless => {
            if ctx.tag == PORT_POWER
                && wireless::update(ctx.world, session.site, |transmitter| {
                    transmitter.redstone = transmitter.redstone.next();
                    true
                })
            {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            } else if (REMOVE_UPGRADE..REMOVE_UPGRADE + 4).contains(&ctx.tag) {
                let index = (ctx.tag - REMOVE_UPGRADE) as usize;
                let prepared = settings::prepare::<wireless::Transmitter, _>(
                    ctx.world,
                    session.site,
                    |state| (index < state.upgrades.len()).then(|| state.upgrades.remove(index)),
                );
                if let Some((snapshot, replacement, upgrade)) = prepared {
                    if player_storage::receive(
                        api,
                        &ctx.player,
                        ctx.world,
                        session.site,
                        &snapshot,
                        &replacement,
                        &upgrade.raw,
                    ) {
                        let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
                    } else {
                        ctx.player
                            .action_bar("Upgrade delivery unavailable; transmitter unchanged");
                    }
                }
            }
        }
        Role::External => {
            if let Some(edit) = provider_priority::Edit::read_external(&snapshot.nbt, ctx.tag) {
                edit.show(&ctx.player, ctx.world, session.site);
                return;
            }
            let changed = match ctx.tag {
                EXTERNAL_ALLOW => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.allowlist = !policy.allowlist;
                    true
                }),
                EXTERNAL_INSERT => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.can_insert = !policy.can_insert;
                    true
                }),
                EXTERNAL_EXTRACT => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.can_extract = !policy.can_extract;
                    true
                }),
                EXTERNAL_PRIORITY_UP | EXTERNAL_PRIORITY_DOWN => {
                    transfer::update_external(ctx.world, session.site, |policy| {
                        let step = if ctx.tag == EXTERNAL_PRIORITY_UP {
                            1
                        } else {
                            -1
                        };
                        let priority = policy.insert_priority.wrapping_add(step);
                        policy.insert_priority = priority;
                        policy.extract_priority = priority;
                        true
                    })
                }
                EXTERNAL_POWER => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.redstone = policy.redstone.next();
                    true
                }),
                EXTERNAL_FUZZY => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.fuzzy = !policy.fuzzy;
                    true
                }),
                EXTERNAL_RESOURCE => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.fluid_edit = !policy.fluid_edit;
                    true
                }),
                EXTERNAL_CLEAR => transfer::update_external(ctx.world, session.site, |policy| {
                    policy.clear_filters()
                }),
                tag if (REMOVE_FILTER..REMOVE_FILTER + transfer::FILTER_SLOTS as u64)
                    .contains(&tag) =>
                {
                    cursor_ghost(&api, &ctx).is_some_and(|held| {
                        transfer::update_external(ctx.world, session.site, |policy| {
                            policy.set_filter((tag - REMOVE_FILTER) as usize, held.as_ref())
                        })
                    })
                }
                _ => false,
            };
            if changed {
                let _ = show(&ctx.player, ctx.world, session.site, 0, session.opened);
            }
        }
        _ => {}
    }
}
