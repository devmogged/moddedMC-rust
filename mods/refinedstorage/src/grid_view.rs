//! Native grid and machine view construction.
use super::*;

pub(super) fn show(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    page: usize,
    opened: Opened,
) -> bool {
    if opened == Opened::AtBlock
        && RUNTIME.get().copied().is_some_and(|api| {
            current_block(api, world, site, Role::Grid)
                && grid_search::deferred::requires_open(api, world, site)
        })
    {
        return grid_search::deferred::open(player, world, site, page);
    }
    show_view(player, world, site, page, opened, ViewMode::Overview)
}

pub(super) enum ViewMode<'a> {
    Overview,
    Request(autocrafting::Resource, u64),
    ExactRequest(autocrafting::Resource, request::Quantity, request::Browser),
    ProcessingAmount(processing::AmountSlot),
    PatternStation,
    ProviderPriority(provider_priority::Edit),
    Deposit,
    ManagerSearch(&'a str),
    GridSearch(&'a str),
    PatternEdit(&'a str, u64),
    PatternWindow(&'a str, usize, Option<u64>),
}

pub(super) fn show_view(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    page: usize,
    opened: Opened,
    view: ViewMode<'_>,
) -> bool {
    show_view_scoped(player, world, site, page, opened, view, None)
}

pub(super) fn show_view_scoped(
    player: &Player<'_>,
    world: World<'_>,
    site: Pos,
    page: usize,
    opened: Opened,
    view: ViewMode<'_>,
    expected_wired: Option<bridge::WiredGrid>,
) -> bool {
    let (query, update) = match &view {
        ViewMode::GridSearch(query) => (*query, None),
        ViewMode::PatternEdit(query, id) => (*query, Some(*id)),
        ViewMode::PatternWindow(query, _, id) => (*query, *id),
        _ => ("", None),
    };
    let mut processing_row = match &view {
        ViewMode::PatternWindow(_, row, _) => *row,
        _ => 0,
    };
    let processing_amount = match &view {
        ViewMode::ProcessingAmount(slot) => Some(*slot),
        _ => None,
    };
    let priority_edit = match &view {
        ViewMode::ProviderPriority(edit) => Some(*edit),
        _ => None,
    };
    let station = matches!(view, ViewMode::PatternStation);
    let mut preview_browser = match &view {
        ViewMode::ExactRequest(_, _, state) => *state,
        _ => request::Browser::default(),
    };
    let (request, deposit, manager_search) = match view {
        ViewMode::Overview
        | ViewMode::GridSearch(_)
        | ViewMode::PatternEdit(_, _)
        | ViewMode::PatternWindow(_, _, _)
        | ViewMode::ProcessingAmount(_)
        | ViewMode::ProviderPriority(_)
        | ViewMode::PatternStation => (None, false, ""),
        ViewMode::Request(key, units) => {
            let Some(amount) = request::Quantity::from_storage(units, key.item().is_none()) else {
                return false;
            };
            (Some((key, amount)), false, "")
        }
        ViewMode::ExactRequest(key, amount, _) => (Some((key, amount)), false, ""),
        ViewMode::Deposit => (None, true, ""),
        ViewMode::ManagerSearch(query) => (None, false, query),
    };
    let Some(api) = RUNTIME.get().copied() else {
        return false;
    };
    let Some(dim) = world.dimension_id() else {
        return false;
    };
    let wireless = if opened.wireless() {
        let Some(access) =
            current_wireless_site(api, world, player, opened).filter(|access| access.site == site)
        else {
            return false;
        };
        Some(access)
    } else {
        if !within_reach(player, dim, site) {
            return false;
        }
        None
    };
    let Some(snapshot) = world.entity_snapshot(site) else {
        return false;
    };
    let Some((definition, _)) = blocks::kind(api.content, snapshot.state) else {
        return false;
    };
    let wireless_wired = wireless.and_then(|access| access.wired);
    if opened.wireless()
        && definition.role != wireless_wired.map_or(Role::Controller, |_| Role::Wireless)
    {
        return false;
    }
    let role = if opened.monitor() {
        Role::Monitor
    } else if wireless_wired.is_some() {
        Role::Controller
    } else {
        definition.role
    };
    let wired_grid = wireless_wired.or_else(|| {
        (matches!(role, Role::Grid | Role::CraftingGrid)
            && opened == Opened::AtBlock
            && matches!(
                raw_graph(api, world, site),
                Err(network::Error::MissingController)
            ))
        .then(|| bridge::with_wired_grid(api, world, site, expected_wired, |_, _, link| Some(link)))
        .flatten()
    });
    if expected_wired.is_some_and(|expected| wired_grid != Some(expected)) {
        return false;
    }
    let relayed_grid = (wired_grid.is_none()
        && role == Role::Grid
        && opened == Opened::AtBlock
        && matches!(
            raw_graph(api, world, site),
            Err(network::Error::MissingController)
        ))
    .then(|| bridge::relayed::resolve(api, world, site, None).map(|(_, route)| route))
    .flatten();
    let protected_monitor = wired_grid.is_some_and(bridge::WiredGrid::secured_monitor);
    if !secured_monitor_permissions(api, world, player, wired_grid)
        .unwrap_or_else(|| security_manager::can_open(api, world, site, definition.role, player))
        || ((wired_grid.is_some() || relayed_grid.is_some())
            && !with_item_grid_network(
                api,
                world,
                site,
                wired_grid,
                relayed_grid,
                |source, net| {
                    Some(
                        security_manager::allowed(
                            api,
                            source,
                            net.controller,
                            player,
                            security_manager::Permission::Open,
                        ) && (!protected_monitor
                            || security_manager::allowed(
                                api,
                                source,
                                net.controller,
                                player,
                                security_manager::Permission::Autocrafting,
                            )),
                    )
                },
            )
            .unwrap_or(false))
    {
        player.action_bar("No permission to open this network device");
        return false;
    }
    if !protected_monitor
        && (role == Role::Monitor || request.is_some())
        && !security_manager::allowed(
            api,
            world,
            site,
            player,
            security_manager::Permission::Autocrafting,
        )
    {
        player.action_bar("No permission for network autocrafting");
        return false;
    }
    if opened.discharged(player, dim, site) {
        return show_inactive_wireless(api, player, world, opened);
    }
    if request.is_none()
        && matches!(
            role,
            Role::Autocrafter
                | Role::AutocrafterManager
                | Role::Grid
                | Role::CraftingGrid
                | Role::StorageMonitor
                | Role::Controller
        )
        && let Ok(net) = graph(api, world, site)
    {
        fluid_processing::warm(api, world, &net);
    }
    let mut slots = vec![None; MENU_SLOTS];
    let mut controls = Vec::<Control>::new();
    let mut live_start = None;
    let mut preview_graph = None;
    let mut grid = None;
    let mut tasks = Vec::new();
    let mut monitor_selected = None;
    let mut shown_matrix = None;
    let mut shown_deposit = None;
    let mut shown_manager = None;
    let mut interface_access = None;
    let mut page = page;
    let mut processing_input = None;
    let mut bridge_status = None;
    let title = match role {
        Role::PatternGrid if station && opened == Opened::AtBlock => {
            let Some(access) = pattern_station::render(&snapshot.nbt, &mut slots, &mut controls)
            else {
                return false;
            };
            interface_access = Some(access);
            "Pattern Grid - pattern inventory".into()
        }
        Role::Autocrafter | Role::External if priority_edit.is_some() => {
            let Some(edit) = priority_edit.filter(|p| {
                opened == Opened::AtBlock && p.for_role(role) && p.current(&snapshot.nbt)
            }) else {
                return false;
            };
            edit.render(&mut slots, &mut controls);
            processing_input = Some(edit.draft.to_string());
            format!("{}: {}", edit.title(), edit.draft)
        }
        _ if processing_amount.is_some() => {
            let Some((label, initial)) = processing_amount.and_then(|slot| {
                (role == Role::PatternGrid && opened == Opened::AtBlock).then_some(())?;
                slot.render(api, &snapshot.nbt, &mut slots, &mut controls)
            }) else {
                return false;
            };
            processing_input = Some(initial);
            label
        }
        Role::Controller if deposit && opened.wireless() && !opened.monitor() => {
            let Some((remote, _)) = opened.remote() else {
                return false;
            };
            let Some(inventory) = player.with_entity_context(|_, entity| {
                (0..36)
                    .map(|slot| {
                        if slot == remote.slot {
                            return None;
                        }
                        entity
                            .player_inventory_stack(slot)
                            .as_deref()
                            .and_then(Stack::parse)
                    })
                    .collect::<Vec<_>>()
            }) else {
                return false;
            };
            for (slot, item) in inventory.iter().enumerate() {
                if let Some(item) = item {
                    slots[slot] = Some(item.raw.clone());
                    controls.push(Control {
                        slot: slot as u8,
                        tag: WIRELESS_DEPOSIT_SLOT + slot as u64,
                    });
                }
            }
            slots[45] = Stack::of("minecraft:arrow")
                .and_then(|icon| decorated(&icon, Some("Back to Grid"), &[], false));
            controls.push(Control {
                slot: 45,
                tag: WIRELESS_DEPOSIT_BACK,
            });
            shown_deposit = Some(inventory);
            format!("{} - Deposit inventory", opened.label())
        }
        _ if request.is_some() => {
            let Some((resource, amount)) = &request else {
                return false;
            };
            let Some(built) = request::with_owner(
                api,
                world,
                site,
                player,
                wired_grid,
                opened,
                |source, owner, admitted| {
                    request::build(
                        api,
                        source,
                        (owner, admitted),
                        (resource, *amount),
                        &mut preview_browser,
                        &mut slots,
                        &mut controls,
                    )
                },
            ) else {
                return false;
            };
            if moddedmc_api::native_screen::live_preview_available(player) {
                let can_start = controls.iter().any(|c| c.tag == request::START);
                if !can_start {
                    controls.push(request::start_control());
                }
                live_start = Some(can_start);
            }
            preview_graph = built.graph;
            built.title
        }
        Role::SecurityManager => {
            let Some(title) = security_manager::render(world, site, &mut slots, &mut controls)
            else {
                return false;
            };
            title
        }
        Role::Relay => {
            let Some(title) =
                relay::render(world, site, definition.label, &mut slots, &mut controls)
            else {
                return false;
            };
            title
        }
        Role::NetworkTransmitter => {
            let Some(message) = bridge::render(api, world, site, &mut slots, &mut controls) else {
                return false;
            };
            bridge_status = Some(message);
            "Network Transmitter".into()
        }
        Role::NetworkReceiver => return false,
        Role::Interface => {
            let Some(access) = interface::menu::render(&snapshot.nbt, &mut slots, &mut controls)
            else {
                return false;
            };
            interface_access = Some(access);
            "Interface".to_owned()
        }
        Role::DiskInterface => {
            let Some(title) = disk_interface::render(world, site, &mut slots, &mut controls) else {
                return false;
            };
            title
        }
        Role::Drive => {
            let Some(storage) = disk::load(world, site) else {
                return false;
            };
            for (index, disk) in storage.disks.iter().enumerate() {
                if let Some(disk) = disk {
                    // The menu only needs the disk tier icon. Serializing the
                    // entire on-disk contents into a display stack can exceed
                    // the host's per-slot item NBT bound for a full disk.
                    slots[index] = indicator(disk.tier.item());
                    controls.push(Control {
                        slot: index as u8,
                        tag: EJECT_DISK + index as u64,
                    });
                }
            }
            if !storage_controls(world, site, &mut slots, &mut controls) {
                return false;
            }
            let item_label = format!(
                "Disk Drive - {} / {} items",
                storage.used(),
                if storage.capacity() == u64::MAX {
                    "Unlimited".to_string()
                } else {
                    storage.capacity().to_string()
                }
            );
            if storage.fluid_capacity() > 0 {
                format!(
                    "{item_label}, {} / {} mB",
                    storage.fluid_used(),
                    if storage.fluid_capacity() == u64::MAX {
                        "Unlimited".into()
                    } else {
                        storage.fluid_capacity().to_string()
                    }
                )
            } else {
                item_label
            }
        }
        Role::Storage => {
            let Some(tier) = disk::Tier::from_block(definition.id) else {
                return false;
            };
            let Some(storage) = disk::load_block(world, site, tier) else {
                return false;
            };
            if !storage_controls(world, site, &mut slots, &mut controls) {
                return false;
            }
            format!(
                "Storage Block - {} / {} {}",
                storage.used(),
                tier.capacity_label(),
                if tier.fluid() { "mB" } else { "items" }
            )
        }
        Role::Importer | Role::Exporter => {
            let Some(policy) = transfer::load(world, site, role == Role::Exporter) else {
                return false;
            };
            for (index, item) in policy.filters.iter().enumerate() {
                slots[index] = if let Some(fluid) = &policy.fluid_filters[index] {
                    let name = format!("Fluid: {}", fluid.id);
                    let icon = fluid_storage::bucket_item(fluid);
                    Stack::of(icon.as_deref().unwrap_or("minecraft:bucket"))
                        .and_then(|icon| decorated(&icon, Some(&name), &[], false))
                } else {
                    item.as_ref().and_then(|item| item.with_count(1))
                };
                controls.push(Control {
                    slot: index as u8,
                    tag: REMOVE_FILTER + index as u64,
                });
            }
            for (index, upgrade) in policy.upgrades.iter().enumerate() {
                let slot = 18 + index;
                slots[slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: slot as u8,
                    tag: REMOVE_UPGRADE + index as u64,
                });
            }
            slots[45] = indicator(if policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            });
            slots[49] = indicator(policy.redstone.icon());
            slots[51] = Stack::of(if policy.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if policy.fuzzy {
                        "Fuzzy mode: On"
                    } else {
                        "Fuzzy mode: Off"
                    }),
                    &[],
                    false,
                )
            });
            slots[53] = indicator("minecraft:barrier");
            if role == Role::Exporter {
                export_status::render(world, site, snapshot.incarnation, &policy, &mut slots);
                slots[47] = Stack::of("minecraft:clock")
                    .and_then(|icon| decorated(&icon, Some(policy.scheduling.name()), &[], false));
                controls.push(Control {
                    slot: 47,
                    tag: PORT_SCHEDULE,
                });
            }
            slots[48] = Stack::of(if policy.fluid_edit {
                "minecraft:water_bucket"
            } else {
                "minecraft:bucket"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if policy.fluid_edit {
                        "Ghost input: Fluid"
                    } else {
                        "Ghost input: Item"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 48,
                tag: PORT_RESOURCE,
            });
            controls.extend([
                Control {
                    slot: 45,
                    tag: PORT_TOGGLE,
                },
                Control {
                    slot: 49,
                    tag: PORT_POWER,
                },
                Control {
                    slot: 51,
                    tag: PORT_FUZZY,
                },
                Control {
                    slot: 53,
                    tag: PORT_CLEAR,
                },
            ]);
            let rate = u64::from(policy.rate());
            let amount = if policy.fluid_edit {
                format!("{} mB", rate * fluid_storage::BUCKET)
            } else {
                format!("{rate} items")
            };
            let rule = if policy.allowlist { "Allow" } else { "Deny" };
            format!(
                "{} - {rule} - {amount}/{}t",
                definition.label,
                policy.work_tick_rate()
            )
        }
        Role::Wireless => {
            let Some(transmitter) = wireless::load(world, site) else {
                return false;
            };
            for (index, upgrade) in transmitter.upgrades.iter().enumerate() {
                let slot = 18 + index;
                slots[slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: slot as u8,
                    tag: REMOVE_UPGRADE + index as u64,
                });
            }
            slots[49] = Stack::of(transmitter.redstone.icon())
                .and_then(|icon| decorated(&icon, Some(transmitter.redstone.name()), &[], false));
            controls.push(Control {
                slot: 49,
                tag: PORT_POWER,
            });
            if transmitter.enabled(world, site) {
                format!("Wireless Transmitter - {} blocks", transmitter.range())
            } else {
                "Wireless Transmitter - Inactive".to_owned()
            }
        }
        Role::StorageMonitor => {
            let Some(config) = storage_monitor::load(world, site) else {
                return false;
            };
            if let Some(resource) = &config.fluid {
                let name = format!("Fluid: {}", resource.id);
                slots[0] = Stack::of(
                    fluid_storage::bucket_item(resource)
                        .as_deref()
                        .unwrap_or("minecraft:bucket"),
                )
                .and_then(|icon| decorated(&icon, Some(&name), &[], false));
            } else if let Some(filter) = &config.filter {
                slots[0] = filter.with_count(1);
            }
            controls.push(Control {
                slot: 0,
                tag: REMOVE_FILTER,
            });
            let amount = config.amount(api, world, site).map(|amount| {
                if config.fluid.is_some() {
                    format!("{amount} mB")
                } else {
                    amount.to_string()
                }
            });
            for (slot, tag, icon, label) in [
                (
                    45,
                    storage_monitor::WITHDRAW_STACK,
                    "minecraft:chest",
                    "Withdraw a stack",
                ),
                (
                    46,
                    storage_monitor::WITHDRAW_ONE,
                    "minecraft:hopper",
                    "Withdraw one",
                ),
                (
                    47,
                    storage_monitor::RESOURCE_TYPE,
                    "minecraft:bucket",
                    if config.fluid_edit {
                        "Ghost input: fluid alternative"
                    } else {
                        "Ghost input: item"
                    },
                ),
                (
                    49,
                    storage_monitor::REDSTONE,
                    config.redstone.icon(),
                    config.redstone.name(),
                ),
                (
                    51,
                    storage_monitor::FUZZY,
                    if config.fuzzy {
                        "minecraft:lime_dye"
                    } else {
                        "minecraft:gray_dye"
                    },
                    if config.fuzzy {
                        "Fuzzy display: On"
                    } else {
                        "Fuzzy display: Off"
                    },
                ),
            ] {
                slots[slot] =
                    Stack::of(icon).and_then(|icon| decorated(&icon, Some(label), &[], false));
                controls.push(Control {
                    slot: slot as u8,
                    tag,
                });
            }
            format!(
                "Storage Monitor - {}",
                amount.unwrap_or_else(|| "No count".to_owned())
            )
        }
        Role::Detector => {
            let Some(config) = detector::load(world, site) else {
                return false;
            };
            if let Some(resource) = &config.fluid {
                let label = format!("Fluid: {}", resource.id);
                slots[0] = Stack::of(
                    fluid_storage::bucket_item(resource)
                        .as_deref()
                        .unwrap_or("minecraft:bucket"),
                )
                .and_then(|item| decorated(&item, Some(&label), &[], false));
            } else if let Some(filter) = &config.filter {
                slots[0] = filter.with_count(1);
            }
            controls.push(Control {
                slot: 0,
                tag: REMOVE_FILTER,
            });
            slots[45] = Stack::of("minecraft:comparator")
                .and_then(|icon| decorated(&icon, Some(config.mode.name()), &[], false));
            controls.push(Control {
                slot: 45,
                tag: DETECTOR_MODE,
            });
            slots[46] = Stack::of(if config.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if config.fuzzy {
                        "Fuzzy mode: On"
                    } else {
                        "Fuzzy mode: Off"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 46,
                tag: DETECTOR_FUZZY,
            });
            for (index, step) in detector::STEPS.iter().enumerate() {
                let slot = 47 + index;
                let icon = if *step < 0 {
                    "minecraft:red_stained_glass_pane"
                } else {
                    "minecraft:lime_stained_glass_pane"
                };
                slots[slot] = Stack::of(icon)
                    .and_then(|icon| decorated(&icon, Some(&format!("{step:+}")), &[], false));
                controls.push(Control {
                    slot: slot as u8,
                    tag: DETECTOR_STEP + index as u64,
                });
            }
            for (index, step) in detector::DECIMAL_STEPS.iter().enumerate() {
                let slot = 36 + index;
                let icon = if *step < 0 {
                    "minecraft:red_stained_glass_pane"
                } else {
                    "minecraft:lime_stained_glass_pane"
                };
                let label = format!("{:+.3}", *step as f64 / 1000.0);
                slots[slot] =
                    Stack::of(icon).and_then(|icon| decorated(&icon, Some(&label), &[], false));
                controls.push(Control {
                    slot: slot as u8,
                    tag: DETECTOR_DECIMAL_STEP + index as u64,
                });
            }
            slots[53] = Stack::of("minecraft:bucket").and_then(|icon| {
                decorated(
                    &icon,
                    Some(if config.fluid_edit {
                        "Ghost input: fluid alternative"
                    } else {
                        "Ghost input: item"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 53,
                tag: DETECTOR_RESOURCE,
            });
            format!(
                "{} - {} {}{}",
                definition.label,
                config.mode.name(),
                config.display_amount(),
                if config.fluid.is_some() { " B" } else { "" }
            )
        }
        Role::Constructor => {
            let Some(title) = constructor::render(world, site, &mut slots, &mut controls) else {
                return false;
            };
            title
        }
        Role::Destructor => {
            let Some(config) = destructor::load(world, site) else {
                return false;
            };
            for (index, item) in config.filters.iter().enumerate() {
                slots[index] = if let Some(fluid) = &config.fluid_filters[index] {
                    let label = format!("Fluid: {}", fluid.id);
                    let icon = fluid_storage::bucket_item(fluid);
                    Stack::of(icon.as_deref().unwrap_or("minecraft:bucket"))
                        .and_then(|item| decorated(&item, Some(&label), &[], false))
                } else {
                    item.as_ref().and_then(|item| item.with_count(1))
                };
                controls.push(Control {
                    slot: index as u8,
                    tag: REMOVE_FILTER + index as u64,
                });
            }
            for (index, upgrade) in config.upgrades.iter().enumerate() {
                let slot = 18 + index;
                slots[slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: slot as u8,
                    tag: REMOVE_UPGRADE + index as u64,
                });
            }
            slots[45] = indicator(if config.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            });
            slots[47] = indicator(if config.pickup {
                "minecraft:hopper"
            } else {
                "minecraft:gray_dye"
            });
            slots[49] = indicator(config.redstone.icon());
            slots[51] = Stack::of(if config.fluid_edit {
                "minecraft:water_bucket"
            } else {
                "minecraft:iron_ingot"
            })
            .and_then(|item| {
                decorated(
                    &item,
                    Some(if config.fluid_edit {
                        "Filter resource: Fluid"
                    } else {
                        "Filter resource: Item"
                    }),
                    &[],
                    false,
                )
            });
            slots[53] = indicator("minecraft:barrier");
            controls.extend([
                Control {
                    slot: 45,
                    tag: PORT_TOGGLE,
                },
                Control {
                    slot: 47,
                    tag: DESTRUCTOR_PICKUP,
                },
                Control {
                    slot: 49,
                    tag: PORT_POWER,
                },
                Control {
                    slot: 51,
                    tag: DESTRUCTOR_RESOURCE,
                },
                Control {
                    slot: 53,
                    tag: PORT_CLEAR,
                },
            ]);
            format!(
                "{} - {}{}",
                definition.label,
                if config.allowlist { "Allow" } else { "Deny" },
                if config.pickup {
                    " - Picks up items"
                } else {
                    ""
                }
            )
        }
        Role::External => {
            let Some(policy) = transfer::load_external(world, site) else {
                return false;
            };
            for (index, item) in policy.filters.iter().enumerate() {
                slots[index] = item
                    .as_ref()
                    .and_then(|item| item.with_count(1))
                    .or_else(|| {
                        let bucket =
                            fluid_storage::bucket_item(policy.fluid_filters[index].as_ref()?)?;
                        Stack::of(&bucket).map(|stack| stack.raw)
                    });
                controls.push(Control {
                    slot: index as u8,
                    tag: REMOVE_FILTER + index as u64,
                });
            }
            slots[45] = indicator(if policy.allowlist {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            });
            slots[46] = indicator(if policy.can_insert {
                "minecraft:hopper"
            } else {
                "minecraft:barrier"
            });
            slots[47] = indicator(if policy.can_extract {
                "minecraft:dropper"
            } else {
                "minecraft:barrier"
            });
            slots[48] = indicator("minecraft:gold_nugget");
            slots[49] = indicator("minecraft:iron_nugget");
            slots[50] = indicator(policy.redstone.icon());
            slots[51] = Stack::of(if policy.fuzzy {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            })
            .and_then(|icon| {
                decorated(
                    &icon,
                    Some(if policy.fuzzy {
                        "Fuzzy mode: On"
                    } else {
                        "Fuzzy mode: Off"
                    }),
                    &[],
                    false,
                )
            });
            slots[52] = Stack::of(if policy.fluid_edit {
                "minecraft:water_bucket"
            } else {
                "minecraft:iron_ingot"
            })
            .and_then(|icon| {
                let label = if policy.fluid_edit {
                    "Filter resource: Fluid"
                } else {
                    "Filter resource: Item"
                };
                decorated(&icon, Some(label), &[], false)
            });
            slots[53] = indicator("minecraft:barrier");
            provider_priority::external_buttons(&policy, &mut slots, &mut controls);
            controls.extend([
                Control {
                    slot: 45,
                    tag: EXTERNAL_ALLOW,
                },
                Control {
                    slot: 46,
                    tag: EXTERNAL_INSERT,
                },
                Control {
                    slot: 47,
                    tag: EXTERNAL_EXTRACT,
                },
                Control {
                    slot: 48,
                    tag: EXTERNAL_PRIORITY_UP,
                },
                Control {
                    slot: 49,
                    tag: EXTERNAL_PRIORITY_DOWN,
                },
                Control {
                    slot: 50,
                    tag: EXTERNAL_POWER,
                },
                Control {
                    slot: 51,
                    tag: EXTERNAL_FUZZY,
                },
                Control {
                    slot: 52,
                    tag: EXTERNAL_RESOURCE,
                },
                Control {
                    slot: 53,
                    tag: EXTERNAL_CLEAR,
                },
            ]);
            let priorities = if policy.insert_priority == policy.extract_priority {
                format!("P{}", policy.insert_priority)
            } else {
                format!(
                    "In P{} / Out P{}",
                    policy.insert_priority, policy.extract_priority
                )
            };
            format!(
                "External Storage {} / {} / {} / {}",
                priorities,
                if policy.can_insert { "In" } else { "No In" },
                if policy.can_extract { "Out" } else { "No Out" },
                policy.redstone.name(),
            )
        }
        Role::AutocrafterManager => {
            let Some(projection) = manager::render(
                api,
                world,
                site,
                player,
                (page, manager_search),
                &mut slots,
                &mut controls,
            ) else {
                return false;
            };
            page = projection.number;
            shown_manager = projection.target;
            projection.title
        }
        Role::Autocrafter => {
            let Some(state) = autocrafting::load(world, site) else {
                return false;
            };
            let (root, chain) = network::chain_status(|at| loaded_node(api, world, at), site);
            let (status, detail, chain_icon) = match chain {
                network::ChainStatus::Independent => (
                    "Not chained",
                    "If another autocrafter is facing this one, they'll form a chain, allowing you to have more patterns going into a single machine.",
                    "minecraft:iron_nugget",
                ),
                network::ChainStatus::Head => (
                    "Chained",
                    "This autocrafter is the head of the chain.",
                    "minecraft:lead",
                ),
                network::ChainStatus::Member => (
                    "Chained",
                    "This autocrafter is part of a chain.",
                    "minecraft:lead",
                ),
                network::ChainStatus::Unresolved => (
                    "Unresolved chain",
                    "The machine-side autocrafter could not be resolved.",
                    "minecraft:barrier",
                ),
            };
            provider_priority::side_button(state.priority, &mut slots, &mut controls);
            slots[50] = Stack::of(chain_icon)
                .and_then(|icon| decorated(&icon, Some(status), &[detail.to_owned()], false));
            slots[51] = Stack::of("minecraft:spyglass").and_then(|icon| {
                decorated(
                    &icon,
                    Some(if state.hidden_from_manager {
                        "Hidden from Autocrafter Manager"
                    } else {
                        "Visible to Autocrafter Manager"
                    }),
                    &[],
                    false,
                )
            });
            controls.push(Control {
                slot: 51,
                tag: AUTO_MANAGER_VISIBLE,
            });
            slots[53] = indicator(state.redstone.icon());
            controls.push(Control {
                slot: 53,
                tag: AUTO_POWER,
            });
            // The lock mode's button, glinting while the Autocrafter is locked.
            let icon = match state.lock_mode {
                autocrafting::LockMode::Never => "minecraft:tripwire_hook",
                autocrafting::LockMode::UntilRedstonePulseReceived => "minecraft:repeater",
                autocrafting::LockMode::UntilConnectedMachineIsEmpty => "minecraft:hopper",
                autocrafting::LockMode::UntilAllOutputsAreReceived => "minecraft:chest",
                autocrafting::LockMode::UntilHighRedstoneSignal => "minecraft:redstone_block",
                autocrafting::LockMode::UntilLowRedstoneSignal => "minecraft:redstone",
            };
            if matches!(
                chain,
                network::ChainStatus::Independent | network::ChainStatus::Head
            ) {
                slots[52] = Stack::of(icon).and_then(|icon| {
                    decorated(&icon, Some(state.lock_mode.name()), &[], state.locked)
                });
                controls.push(Control {
                    slot: 52,
                    tag: AUTO_LOCK_MODE,
                });
            }
            for (slot, upgrade) in state.upgrades.iter().enumerate() {
                slots[45 + slot] = Some(upgrade.raw.clone());
                controls.push(Control {
                    slot: 45 + slot as u8,
                    tag: AUTO_REMOVE_UPGRADE + slot as u64,
                });
            }
            for (index, pattern) in state.patterns.iter().enumerate() {
                let Some((result, amount)) = pattern.result_resource() else {
                    continue;
                };
                let tasks = state.tasks_for(&result);
                slots[index] = result.icon(amount).map(|icon| icon.raw);
                slots[18 + index] = indicator(if tasks > 0 {
                    "minecraft:clock"
                } else {
                    "minecraft:barrier"
                });
                controls.push(Control {
                    slot: index as u8,
                    tag: AUTO_QUEUE + index as u64,
                });
                controls.push(Control {
                    slot: (18 + index) as u8,
                    tag: AUTO_EJECT + index as u64,
                });
                if tasks > 0 {
                    slots[27 + index] = indicator("minecraft:red_dye");
                    controls.push(Control {
                        slot: (27 + index) as u8,
                        tag: AUTO_DEQUEUE + index as u64,
                    });
                }
            }
            format!(
                "{} - {} / {} patterns / {} tasks / {}",
                autocrafter_name(api, world, root, chain),
                status,
                state.patterns.len(),
                state.tasks.len(),
                state.redstone.name()
            )
        }
        Role::Controller if !opened.wireless() => {
            let Some((stored, capacity)) = energy::status(api, world, site) else {
                return false;
            };
            let (icon, label) = if definition.base() == "refinedstorage:creative_controller" {
                ("minecraft:netherite_block", "Unlimited FE".to_owned())
            } else {
                ("minecraft:redstone", format!("{stored} / {capacity} FE"))
            };
            slots[22] = Stack::of(icon).and_then(|item| decorated(&item, Some(&label), &[], false));
            format!("{} - {label}", definition.label)
        }
        Role::Grid | Role::CraftingGrid | Role::PatternGrid | Role::Controller => {
            let preferences = grid_preferences::get(world, player);
            let scope = if let Some(link) = wireless_wired {
                grid_search::StockScope::PaidWireless(
                    link,
                    matches!(opened, Opened::WirelessGrid(_)),
                )
            } else if let Some(link) = wired_grid {
                grid_search::StockScope::Receiver(link)
            } else if let Some(route) = relayed_grid {
                grid_search::StockScope::Relayed(route)
            } else if role == Role::Grid && opened == Opened::AtBlock {
                grid_search::StockScope::Source
            } else {
                grid_search::StockScope::Local
            };
            if relayed_grid.is_none()
                && (matches!(role, Role::Grid | Role::CraftingGrid)
                    || (role == Role::Controller
                        && opened.wireless()
                        && (wireless_wired.is_none()
                            || fluid_storage::charged_receiver_available(opened, wireless_wired))))
            {
                // The crafting matrix uses slots 36..44 and its stack-craft
                // control owns 48. Reserve the last catalogue cell instead.
                let fluid_slot = if role == Role::CraftingGrid { 34 } else { 48 };
                slots[fluid_slot] = Stack::of("minecraft:water_bucket")
                    .and_then(|icon| decorated(&icon, Some("Fluid storage"), &[], false));
                controls.push(Control {
                    slot: fluid_slot as u8,
                    tag: fluid_storage::OPEN,
                });
            }
            let Some((requests, serial)) = with_item_grid_network(
                api,
                world,
                site,
                wired_grid,
                relayed_grid,
                |source, net| grid_search::resources(api, source, net, preferences, query, scope),
            ) else {
                return false;
            };
            grid_preferences::buttons(preferences, &mut slots, &mut controls, [50, 51, 52]);
            if opened.wireless() && wireless_wired.is_none() {
                slots[49] = Stack::of("minecraft:hopper")
                    .and_then(|icon| decorated(&icon, Some("Deposit from inventory"), &[], false));
                controls.push(Control {
                    slot: 49,
                    tag: WIRELESS_DEPOSIT,
                });
            }
            let processing_editor = if role == Role::PatternGrid {
                let Some(editor) = processing::load_editor(world, site) else {
                    return false;
                };
                Some(editor)
            } else {
                None
            };
            let pattern_type = if role == Role::PatternGrid {
                let Some(pattern_type) = pattern_type(world, site) else {
                    return false;
                };
                pattern_type
            } else {
                special::PatternType::Crafting
            };
            let processing_mode = pattern_type == special::PatternType::Processing;
            let editor_mode = pattern_type != special::PatternType::Crafting;
            let per_page = per_page(role, pattern_type);
            // The selected input's tags take the catalogue's place.
            let alternatives_open = processing_editor
                .as_ref()
                .is_some_and(|editor| editor.enabled && editor.selected.is_some());
            if role == Role::PatternGrid && !alternatives_open {
                pattern_station::entrance(
                    if editor_mode { 18 + per_page } else { per_page },
                    &mut slots,
                    &mut controls,
                );
            }
            let (count, total_pages) = if alternatives_open {
                page = 0;
                (requests.len(), 1)
            } else {
                let mut panel = grid_search::Grid::new(
                    preferences,
                    if editor_mode { 18 } else { 0 },
                    per_page,
                    scope,
                    &mut controls,
                );
                panel.serial = serial;
                let counts = panel.draw(requests, query, &mut page, &mut slots);
                grid = Some(panel);
                counts
            };
            if processing_mode {
                let Some(editor) = processing_editor.as_ref() else {
                    return false;
                };
                let maximum = editor.pattern.last_row();
                processing_row = processing_row.min(maximum);
                if let Some(selected) = editor.selected
                    && !(processing_row * 3..processing_row * 3 + processing::WINDOW)
                        .contains(&selected)
                {
                    processing_row = (selected / 3).min(maximum);
                }
                let row_start = processing_row * 3;
                let range =
                    row_start..(row_start + processing::WINDOW).min(editor.pattern.inputs.len());
                for (index, item) in editor.pattern.inputs[range.clone()].iter().enumerate() {
                    slots[index] = item
                        .as_ref()
                        .and_then(|item| item.icon(api))
                        .and_then(|item| {
                            if editor.selected == Some(row_start + index) {
                                decorated(&item, None, &[], true)
                            } else {
                                Some(item.raw)
                            }
                        });
                    controls.push(Control {
                        slot: index as u8,
                        tag: PROCESSING_INPUT_SELECT + index as u64,
                    });
                }
                for (index, item) in editor.pattern.outputs[range].iter().enumerate() {
                    slots[9 + index] = item
                        .as_ref()
                        .and_then(|item| item.icon(api))
                        .map(|item| item.raw);
                    controls.push(Control {
                        slot: (9 + index) as u8,
                        tag: PROCESSING_OUTPUT_SELECT + index as u64,
                    });
                }
                if !alternatives_open {
                    for (slot, tag, enabled, label) in [
                        (
                            42,
                            PROCESSING_ROW_UP,
                            processing_row > 0,
                            "Previous pattern row",
                        ),
                        (
                            43,
                            PROCESSING_ROW_DOWN,
                            processing_row < maximum,
                            "Next pattern row",
                        ),
                    ] {
                        controls.push(Control { slot, tag });
                        if enabled {
                            slots[usize::from(slot)] = Stack::of("minecraft:arrow")
                                .and_then(|icon| decorated(&icon, Some(label), &[], false));
                        }
                    }
                    slots[44] = Stack::of(if editor.sample_fluid {
                        "minecraft:water_bucket"
                    } else {
                        "minecraft:bucket"
                    })
                    .and_then(|icon| {
                        decorated(
                            &icon,
                            Some(if editor.sample_fluid {
                                "Sample fluid"
                            } else {
                                "Sample item"
                            }),
                            &[],
                            false,
                        )
                    });
                    controls.push(Control {
                        slot: 44,
                        tag: PROCESSING_SAMPLE_TYPE,
                    });
                }
                slots[46] = indicator("minecraft:barrier");
                slots[47] = indicator("minecraft:barrier");
                slots[48] = indicator("minecraft:crafting_table");
                slots[49] = indicator("minecraft:name_tag");
                if alternatives_open
                    && let Some(index) = editor.selected
                    && let Some(input) = editor.pattern.inputs[index]
                        .as_ref()
                        .and_then(processing::Sample::item)
                {
                    let allowed = &editor.pattern.alternatives[index];
                    for (n, tag) in alternative_tags(api, input).iter().enumerate() {
                        // A member other than the input shows what the tag adds.
                        let member = api
                            .tags
                            .and_then(|tags| tags.values("item", tag))
                            .and_then(|ids| ids.into_iter().find(|id| *id != input.id))
                            .and_then(|id| Stack::of(&id))
                            .unwrap_or_else(|| input.clone());
                        slots[18 + n] = decorated(
                            &member,
                            Some(&format!("#{tag}")),
                            &[],
                            allowed.binary_search(tag).is_ok(),
                        );
                        controls.push(Control {
                            slot: (18 + n) as u8,
                            tag: PROCESSING_ALTERNATIVE + n as u64,
                        });
                    }
                }
                controls.extend([
                    Control {
                        slot: 46,
                        tag: PROCESSING_CLEAR_INPUTS,
                    },
                    Control {
                        slot: 47,
                        tag: PROCESSING_CLEAR_OUTPUTS,
                    },
                    Control {
                        slot: 49,
                        tag: PROCESSING_ALTERNATIVES,
                    },
                ]);
                pattern_type_button(pattern_type, &mut slots, &mut controls);
                format!(
                    "Processing Pattern - {} input / {} output",
                    editor.pattern.inputs.iter().flatten().count(),
                    editor.pattern.outputs.iter().flatten().count(),
                )
            } else if editor_mode {
                let Some(editor) = special::load(world, site) else {
                    return false;
                };
                if pattern_type == special::PatternType::Stonecutter {
                    slots[0] = editor
                        .stonecutter_input
                        .as_ref()
                        .map(|item| item.raw.clone());
                    controls.push(Control {
                        slot: 0,
                        tag: STONECUTTER_INPUT,
                    });
                    let results = editor
                        .stonecutter_input
                        .as_ref()
                        .and_then(|input| stonecutter_results(api, world, input))
                        .unwrap_or_default();
                    for (n, result) in results
                        .iter()
                        .take(usize::from(special::STONECUTTER_RESULTS))
                        .enumerate()
                    {
                        let selected = editor.stonecutter_output.as_ref().is_some_and(|output| {
                            output.same_item(result) && output.count == result.count
                        });
                        slots[1 + n] = decorated(result, None, &[], selected);
                    }
                    controls.extend((0..special::STONECUTTER_RESULTS).map(|n| Control {
                        slot: (1 + n) as u8,
                        tag: STONECUTTER_OUTPUT + u64::from(n),
                    }));
                } else {
                    for (index, item) in editor.smithing.iter().enumerate() {
                        slots[index] = item.as_ref().map(|item| item.raw.clone());
                        controls.push(Control {
                            slot: index as u8,
                            tag: SMITHING_INPUT + index as u64,
                        });
                    }
                    slots[4] =
                        smithing_result(api, world, &editor.smithing).map(|result| result.raw);
                }
                slots[46] = indicator("minecraft:barrier");
                controls.push(Control {
                    slot: 46,
                    tag: PATTERN_EDITOR_CLEAR,
                });
                pattern_type_button(pattern_type, &mut slots, &mut controls);
                format!("{} Pattern", pattern_type.name())
            } else if role == Role::CraftingGrid {
                let Some((saved, pattern)) = matrix::load(world, site) else {
                    return false;
                };
                for (index, item) in saved.items.iter().enumerate() {
                    slots[matrix_menu::FIRST + index] = item.as_ref().map(|item| item.raw.clone());
                }
                matrix_menu::result_slots(api, world, &pattern, &mut slots);
                controls.extend(matrix_menu::controls());
                slots[35] = Stack::of("minecraft:chest").and_then(|icon| {
                    decorated(&icon, Some("Clear matrix to inventory"), &[], false)
                });
                controls.push(Control {
                    slot: 35,
                    tag: CLEAR_TO_INVENTORY,
                });
                slots[46] = indicator("minecraft:barrier");
                controls.push(Control {
                    slot: 46,
                    tag: CLEAR_PATTERN,
                });
                shown_matrix = Some(saved);
                format!(
                    "{} - {} items / {} pages",
                    definition.label, count, total_pages
                )
            } else if role == Role::PatternGrid {
                let Some(pattern) = craft::load(world, site) else {
                    return false;
                };
                for (index, item) in pattern.slots.iter().enumerate() {
                    slots[36 + index] = item.as_ref().map(|item| item.raw.clone());
                    controls.push(Control {
                        slot: (36 + index) as u8,
                        tag: PATTERN_SELECT + index as u64,
                    });
                }
                slots[46] = indicator("minecraft:barrier");
                controls.push(Control {
                    slot: 46,
                    tag: CLEAR_PATTERN,
                });
                if let Some(choices) = matching_recipes(api.crafting, world, &pattern) {
                    if let Some(recipe) = pattern.selected_recipe(&choices) {
                        slots[49] = Some(recipe.result.clone());
                    }
                    if choices.len() > 1 {
                        slots[47] = indicator("minecraft:arrow");
                    }
                }
                controls.push(Control {
                    slot: 47,
                    tag: CYCLE_RECIPE,
                });
                if role == Role::PatternGrid {
                    slots[35] = Stack::of(if pattern.fuzzy {
                        "minecraft:lime_dye"
                    } else {
                        "minecraft:gray_dye"
                    })
                    .and_then(|icon| {
                        decorated(
                            &icon,
                            Some(if pattern.fuzzy {
                                "Fuzzy mode: On"
                            } else {
                                "Fuzzy mode: Off"
                            }),
                            &[],
                            false,
                        )
                    });
                    controls.push(Control {
                        slot: 35,
                        tag: PATTERN_FUZZY,
                    });
                    pattern_type_button(pattern_type, &mut slots, &mut controls);
                }
                format!(
                    "{} - {} items / {} pages",
                    definition.label, count, total_pages
                )
            } else {
                format!(
                    "{} - {} types / {} pages",
                    if opened.wireless() {
                        opened.label()
                    } else {
                        "Refined Storage"
                    },
                    count,
                    total_pages
                )
            }
        }
        Role::Monitor => {
            let active = opened.remote().is_none_or(|(remote, _)| {
                remote
                    .opening_active()
                    .unwrap_or_else(|| opened.valid(player, dim, site))
            });
            let (title, listed, selected) = monitor::build(
                api,
                world,
                (site, wired_grid),
                active.then_some(player.name()),
                &mut page,
                &mut slots,
                &mut controls,
            );
            tasks = listed;
            monitor_selected = selected;
            if opened.wireless() {
                opened.label().to_owned()
            } else {
                title
            }
        }
        _ => return false,
    };
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let is_matrix = shown_matrix.is_some();
    let samples = grid.as_ref().map(grid_search::Grid::samples);
    let searchable = samples.is_some();
    let is_monitor = role == Role::Monitor;
    let receiver_monitor = is_monitor && wired_grid.is_some();
    let is_manager = role == Role::AutocrafterManager;
    let manager_access = is_manager.then(|| manager::access(shown_manager.as_ref()));
    let edit_amount = request
        .as_ref()
        .map(|(key, amount)| amount.input(key.item().is_none()))
        .or(processing_input);
    let text_player = if is_manager || edit_amount.is_some() || bridge_status.is_some() {
        player.with_entity_context(|_, entity| entity.id())
    } else {
        None
    };
    let display_name = (opened == Opened::AtBlock
        && request.is_none()
        && processing_amount.is_none()
        && !station
        && !deposit
        && matches!(
            role,
            Role::Controller | Role::Grid | Role::CraftingGrid | Role::PatternGrid
        ))
    .then(|| device_title_component(&snapshot.nbt))
    .flatten();
    let session = Session {
        owner: player.name().into(),
        owner_uuid: security_manager::player_uuid(player),
        dimension: dim.into(),
        site,
        role,
        block: definition.role,
        incarnation: snapshot.incarnation,
        state: snapshot.state,
        created: moddedmc_api::tick_count(),
        page,
        opened,
        grid,
        wired_grid,
        snapshot: snapshot.nbt,
        request,
        preview_browser,
        processing_amount,
        priority_edit,
        station,
        processing_row,
        deposit: shown_deposit,
        tasks,
        monitor_selected,
        shown: if searchable || is_monitor || role == Role::Exporter {
            slots.clone()
        } else {
            Vec::new()
        },
        matrix: shown_matrix,
        manager: shown_manager,
        manager_search: manager_search.into(),
        text_player,
        bridge_status: bridge_status.clone(),
    };
    let auto_preview_rows = grid_search::ordinary_auto_preview_rows(api, world, &session);
    // Changing a sample must leave the carried stack available for the next
    // cell. Only the pattern editor with unchanged controls reuses the view.
    if let Some(existing) = update {
        return role == Role::PatternGrid
            && searchable
            && grid_search::publish(api, world, existing, session);
    }
    let Ok(mut sessions) = SESSIONS.lock() else {
        return false;
    };
    let now = moddedmc_api::tick_count();
    sessions.retain(|_, existing| {
        existing.owner != session.owner && now.saturating_sub(existing.created) <= SESSION_TTL
    });
    sessions.insert(id, session);
    HAS_MONITOR_SESSIONS.store(
        sessions.values().any(|s| s.role == Role::Monitor),
        Ordering::Release,
    );
    export_status::HAS_VIEWS.store(
        sessions.values().any(|s| s.role == Role::Exporter),
        Ordering::Release,
    );
    bridge::HAS_VIEWS.store(
        sessions.values().any(|s| s.bridge_status.is_some()),
        Ordering::Release,
    );
    drop(sessions);
    // The released processing ghosts distinguish unmodified empty clicks
    // from Shift. Bind only their live controls, not the catalogue or a
    // physical slot, to the existing button-aware managed result callback.
    let pattern_buttons = controls.iter().fold(0u64, |mask, control| {
        if (PROCESSING_INPUT_SELECT..PROCESSING_INPUT_SELECT + 9).contains(&control.tag)
            || (PROCESSING_OUTPUT_SELECT..PROCESSING_OUTPUT_SELECT + 9).contains(&control.tag)
        {
            mask | (1 << control.slot)
        } else {
            mask
        }
    });
    let opened = if searchable
        || station
        || pattern_buttons != 0
        || is_monitor
        || is_manager
        || matches!(
            role,
            Role::Interface | Role::Exporter | Role::NetworkTransmitter
        )
        || edit_amount.is_some()
    {
        let access = if is_matrix {
            matrix_menu::access()
        } else if let Some(access) = interface_access {
            access
        } else if let Some(access) = manager_access.as_ref() {
            access.clone()
        } else {
            monitor::access().to_vec()
        };
        api.managed.open_with_display_name(
            player,
            api.matrix_kind,
            id,
            (&title, display_name.as_deref()),
            ManagedSlots {
                world,
                access: &access,
                controls: &controls,
                context: &matrix_menu::context(id),
            },
            || Some(slots),
        )
    } else {
        api.menus.open_with_display_name(
            player,
            api.kind,
            id,
            (&title, display_name.as_deref()),
            ActionSlots {
                world,
                access: &[Access {
                    take: false,
                    insert: false,
                }; MENU_SLOTS],
                controls: &controls,
            },
            || Some(slots),
        )
    };
    if !opened
        || (receiver_monitor
            && !wired_grid.is_some_and(|link| {
                monitor::allow_receiver_cancel(player, api.matrix_kind, id, link)
            }))
        || samples.is_some_and(|mask| {
            !api.catalogue
                .allow(player, api.matrix_kind, id, mask, 0, true)
        })
        || (pattern_buttons != 0
            && !api
                .result_actions
                .allow(player, api.matrix_kind, id, pattern_buttons))
        || (is_matrix
            && !api
                .result_actions
                .allow(player, api.matrix_kind, id, matrix_menu::RESULT_ACTIONS))
    {
        if let Ok(mut sessions) = SESSIONS.lock() {
            sessions.remove(&id);
            HAS_MONITOR_SESSIONS.store(
                sessions.values().any(|s| s.role == Role::Monitor),
                Ordering::Release,
            );
            bridge::HAS_VIEWS.store(
                sessions.values().any(|s| s.bridge_status.is_some()),
                Ordering::Release,
            );
        }
        return false;
    }
    if searchable {
        let attached = grid_search::attach(api, player, id, query);
        // Current Companion opts into both modified-input insert and preview.
        // Only the exact ordinary local Auto view uses this binding.
        if attached
            && let Some(rows) = auto_preview_rows
            && moddedmc_api::native_screen::enable_catalogue_insert(
                player,
                api.matrix_kind,
                id,
                rows,
            )
        {
            // Do not retain a partially enabled view. With both current
            // Companion capabilities this binds the exact same owner/rows.
            if !moddedmc_api::native_screen::enable_catalogue_preview(
                player,
                api.matrix_kind,
                id,
                rows,
            ) {
                if let Ok(mut sessions) = SESSIONS.lock() {
                    sessions.remove(&id);
                }
                return false;
            }
        }
        if matches!(role, Role::CraftingGrid | Role::PatternGrid) {
            api.recipe_transfers
                .attach(player, api.matrix_kind, id, grid_transfer::submit);
        }
    }
    if let Some(message) = &bridge_status {
        bridge::present(player, api.matrix_kind, id, message, &controls);
    }
    if let Some(initial) = edit_amount {
        request::present(
            player,
            api.matrix_kind,
            id,
            &initial,
            &controls,
            live_start,
            preview_graph.as_ref(),
        );
    }
    if let Some(access) = manager_access {
        manager::present(
            player,
            api.matrix_kind,
            id,
            manager_search,
            &access,
            &controls,
        );
    }
    // Source ghost slots copy a held stack on click; the stock menu only fires on an empty cursor.
    let ghost_slots = controls
        .iter()
        .filter(|control| {
            pattern_sample(control.tag)
                || matches!(control.tag, PROCESSING_ROW_UP | PROCESSING_ROW_DOWN)
                || (STORAGE_REMOVE..STORAGE_REMOVE + storage_policy::SLOTS as u64)
                    .contains(&control.tag)
                || (matches!(
                    role,
                    Role::Destructor
                        | Role::Constructor
                        | Role::Importer
                        | Role::Exporter
                        | Role::External
                        | Role::Detector
                        | Role::StorageMonitor
                        | Role::DiskInterface
                        | Role::Interface
                ) && (REMOVE_FILTER..REMOVE_FILTER + transfer::FILTER_SLOTS as u64)
                    .contains(&control.tag))
        })
        .fold(0u64, |mask, control| mask | 1 << control.slot);
    let kind =
        if matches!(role, Role::Interface | Role::Exporter) || searchable || pattern_buttons != 0 {
            api.matrix_kind
        } else {
            api.kind
        };
    if ghost_slots != 0 && !api.cursor.accept(player, kind, id, ghost_slots) {
        moddedmc_api::error("refinedstorage: grid ghost slots could not accept cursor clicks");
    }
    true
}
