//! Managed backpack menu view.
use super::*;

pub(super) fn open(
    world: World<'_>,
    entity: Entity<'_>,
    owner: Owner,
    request: OpenRequest,
    now: u64,
) -> bool {
    if !owner.matches(entity) {
        return false;
    }
    let (Some(host), Some(&kind), Some(player)) = (HOST.get(), KIND.get(), entity.as_player())
    else {
        return false;
    };
    let (root_id, root_tier) = match request {
        OpenRequest::Root { bag, tier }
        | OpenRequest::Placed { bag, tier, .. }
        | OpenRequest::Guest { bag, tier, .. } => (bag, tier),
        OpenRequest::From { context, .. } => context.root(),
        OpenRequest::Fresh { .. }
        | OpenRequest::GuestFresh { .. }
        | OpenRequest::Place { .. }
        | OpenRequest::Pickup { .. }
        | OpenRequest::LinkPlaced { .. }
        | OpenRequest::TankCursor { .. }
        | OpenRequest::XpExchange { .. }
        | OpenRequest::ToggleBed { .. }
        | OpenRequest::ReleaseMob { .. } => {
            return false;
        }
    };
    if let OpenRequest::From { context, .. } = request
        && context.owner != owner
    {
        return false;
    }
    if let OpenRequest::From {
        context,
        destination: Destination::SearchFirst,
    } = request
        && (!search_pages::ordinary_context(context)
            || host.menus.gamemaster(&player)
            || host
                .cursor
                .get(&player, kind, context.menu)
                .is_none_or(|cursor| !cursor.is_empty()))
    {
        return false;
    }
    // Inspect the current native cursor before taking STORE_LOCK. Existing
    // unfiltered page controls retain their old behavior; only a live
    // remembered filtered navigation uses this fresh empty-cursor gate.
    let search_page_cursor_empty = match request {
        OpenRequest::From {
            context,
            destination: Destination::Page(page),
        } if search_pages::ordinary_context(context)
            && page < UPGRADES
            && page != context.page =>
        {
            host.cursor
                .get(&player, kind, context.menu)
                .is_some_and(|cursor| cursor.is_empty())
        }
        _ => true,
    };
    let redraw = if let OpenRequest::From {
        context,
        destination,
    } = request
    {
        let image = pending_upgrade_redraw(context);
        if image.is_some() {
            // Read the actual same native menu's cursor before STORE_LOCK.
            // A retired screen must never be reopened by an old request.
            let Some(cursor) = host.cursor.get(&player, kind, context.menu) else {
                return false;
            };
            if !cursor.is_empty() || !matches!(destination, Destination::Page(UPGRADES)) {
                queue_upgrade_redraw(world, context);
                return false;
            }
        }
        image
    } else {
        None
    };
    let placed = match request {
        OpenRequest::Placed { cell, .. } => Some(cell),
        OpenRequest::From { context, .. } => context.placed,
        _ => None,
    };
    let guest_holder = match request {
        OpenRequest::Guest { holder, .. } => Some(holder),
        OpenRequest::From {
            context,
            destination,
        } if context.guest_holder.is_some() => {
            if !guest_destination_supported(context, destination) {
                return false;
            }
            context.guest_holder
        }
        _ => None,
    };
    if !placed.map_or_else(
        || {
            guest_holder.map_or_else(
                || has_unique_loaded_carrier(world, entity, root_id, root_tier),
                |holder| worn::guest_allowed(world, entity, holder, root_id, root_tier),
            )
        },
        |cell| placed_transfer::authorize(world, entity, root_id, root_tier, cell),
    ) {
        player.action_bar("Backpack carrier changed, is missing, or is duplicated.");
        return false;
    }
    let Some(store_lock) = STORE_LOCK.lock().ok() else {
        player.action_bar("Backpack storage is unavailable.");
        return false;
    };
    let Some(mut store) = read(world) else {
        drop(store_lock);
        player.action_bar("Backpack storage is unavailable.");
        return false;
    };
    if placed
        .is_some_and(|cell| !placed_transfer::live_session(world, &store, root_id, root_tier, cell))
    {
        return false;
    }
    if let OpenRequest::From { context, .. } = request {
        let live_redraw = pending_upgrade_redraw(context);
        if live_redraw != redraw {
            if live_redraw.is_some() {
                queue_upgrade_redraw(world, context);
            }
            return false;
        }
    }
    // A nested view occupies the physical parent's menu and may also
    // occupy a different linked bank. A competing viewer cannot replace
    // either the worn admission or the active placed-child screen.
    let Ok(views) = ACTIVE.lock() else {
        return false;
    };
    if views.values().any(|view| {
        let context = view.context;
        (placed.is_some()
            || guest_holder.is_some()
            || context.guest_holder.is_some()
            || (context.placed.is_some() && context.parent.is_some() && context.link.is_some()))
            && (context.root().0 == root_id
                || store.view_uses_bank(context, store.canonical(root_id)))
            && context.owner != owner
    }) {
        return false;
    }
    drop(views);
    let selected = (|| match request {
        OpenRequest::Root { bag, tier } => {
            let page = if !host.menus.gamemaster(&player)
                && store.canonical(bag) == bag
                && store.group_view(bag, tier).is_none()
            {
                store
                    .bags
                    .get(&bag)
                    .and_then(|bag| search_pages::first(bag, world, owner))
                    .unwrap_or(0)
            } else {
                0
            };
            Ok((bag, tier, page, None, false))
        }
        OpenRequest::Guest { bag, tier, .. } | OpenRequest::Placed { bag, tier, .. } => {
            Ok((bag, tier, 0, None, false))
        }
        OpenRequest::Fresh { .. }
        | OpenRequest::GuestFresh { .. }
        | OpenRequest::Place { .. }
        | OpenRequest::Pickup { .. }
        | OpenRequest::LinkPlaced { .. }
        | OpenRequest::TankCursor { .. }
        | OpenRequest::XpExchange { .. }
        | OpenRequest::ToggleBed { .. }
        | OpenRequest::ReleaseMob { .. } => Err("Backpack carrier is not initialized."),
        OpenRequest::From {
            context,
            destination,
        } => {
            if !active(context) {
                return Err("Backpack menu is no longer active.");
            }
            if let Some(message) = store.context_lockout(context) {
                return Err(message);
            }
            if context.parent.is_some()
                && processing::recipe_index(context.page).is_some()
                && (carries_id(world, entity, context.bag)
                    || !no_foreign_carrier(world, Some(entity), context.bag)
                    || host.transfers.snapshot(entity).is_none_or(|snapshot| {
                        stack_bag(&snapshot.cursor).is_some_and(|(id, _)| id == context.bag)
                    }))
            {
                return Err("Nested recipe backpack carrier is duplicated or unavailable.");
            }
            if placed.is_some() && !placed_destination_supported(context.page, destination) {
                return Err("This page is not available for a placed backpack.");
            }
            match destination {
                Destination::SearchFirst => {
                    if store.canonical(context.bag) != context.bag
                        || store.group_view(context.bag, context.tier).is_some()
                    {
                        return Err("Backpack search page is no longer available.");
                    }
                    let bag = store
                        .bags
                        .get(&context.bag)
                        .filter(|bag| search_pages::eligible(bag, world, owner))
                        .ok_or("Backpack search page is no longer available.")?;
                    // Unresolved or unsupported search never chooses a distant
                    // page. Reopen the same real page to restore its normal controls.
                    let page = search_pages::first(bag, world, owner).unwrap_or(context.page);
                    Ok((context.bag, context.tier, page, None, false))
                }
                Destination::Templates(_) => Ok((
                    context.bag,
                    context.carrier_tier(),
                    templates::PAGE,
                    context.parent,
                    false,
                )),
                Destination::Page(page)
                | Destination::RefreshFilter(page)
                | Destination::RefreshCargo(page) => {
                    // A real navigation control can outlive a query edit while
                    // the cursor is occupied. Never open an unrelated page
                    // from that older projected button.
                    if matches!(destination, Destination::Page(_))
                        && search_pages::ordinary_context(context)
                        && page < UPGRADES
                        && page != context.page
                        && let Some(bag) = store.bags.get(&context.bag)
                    {
                        let unavailable = match search_pages::remembered(bag, world, owner) {
                            Some(pages) => {
                                !pages.contains(&page)
                                    || (!bag.settings.search.phrase.trim_matches(' ').is_empty()
                                        && !search_page_cursor_empty)
                            }
                            None if search_pages::eligible(bag, world, owner) => {
                                page.abs_diff(context.page) > 1
                            }
                            None => false,
                        };
                        if unavailable {
                            return Err("Backpack search page is no longer available.");
                        }
                    }
                    Ok((
                        context.bag,
                        context.link.map_or(context.tier, |link| link.carrier_tier),
                        page,
                        context.parent,
                        false,
                    ))
                }
                Destination::Link | Destination::Unlink | Destination::ClearLinker => {
                    if context.parent.is_some() || context.page != 0 {
                        return Err("Open the first backpack page to manage its link.");
                    }
                    let expected = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            views
                                .get(&root_id)
                                .filter(|v| v.context == context)
                                .and_then(|view| view.bag.as_ref())
                                .and_then(|bag| bag.items.first().cloned())
                        })
                        .ok_or("Backpack menu is no longer active.")?;
                    match destination {
                        Destination::Link => store.link_slot(root_id, owner.uuid, &expected)?,
                        Destination::Unlink => store.unlink_secondary(
                            context.link.ok_or("Backpack is not linked.")?,
                            root_id,
                        )?,
                        Destination::ClearLinker => store.clear_linker(root_id, &expected)?,
                        _ => unreachable!(),
                    }
                    // Close admission to the old projection before publishing
                    // the new canonical mapping; no physical carrier changes.
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((root_id, root_tier, 0, None, true))
                }
                Destination::Jukebox(control) => {
                    if !jukebox::transport(world, entity, context, &mut store, control, now) {
                        return Err("Jukebox playback could not be changed.");
                    }
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        false,
                    ))
                }
                Destination::RecipeChoice(index) => {
                    if !processing::is_choice_page(context.page) || context.parent.is_some() {
                        return Err("Recipe selection is no longer active.");
                    }
                    let (expected, choice) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            Some((
                                view.processing_slots.clone()?,
                                view.choices.as_ref()?.get(index)?.clone(),
                            ))
                        })
                        .ok_or("Recipe selection is no longer active.")?;
                    let bag = store
                        .bags
                        .get_mut(&context.bag)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_choice(world, bag, context.page, &expected, &choice)?;
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((context.bag, context.tier, processing::PAGE, None, true))
                }
                Destination::Process(op) => {
                    if context.page != processing::PAGE || context.parent.is_some() {
                        return Err("Open the processing page first.");
                    }
                    let expected = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            views
                                .get(&root_id)
                                .filter(|view| view.context == context)
                                .and_then(|view| view.processing_slots.clone())
                        })
                        .ok_or("Processing menu is no longer active.")?;
                    let bag = store
                        .bags
                        .get_mut(&context.bag)
                        .ok_or("Backpack is missing.")?;
                    if op == processing::Operation::Craft {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref()
                                    .and_then(processing::CraftGrid::decode)
                                    .is_some()
                            })
                            .ok_or("Install a crafting upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::CRAFT_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    if op == processing::Operation::Stonecut {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref()
                                    .and_then(processing::Stonecutter::decode)
                                    .is_some()
                            })
                            .ok_or("Install a stonecutter upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::STONE_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    if op == processing::Operation::Smith {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref()
                                    .and_then(processing::Smithing::decode)
                                    .is_some()
                            })
                            .ok_or("Install a smithing upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::SMITH_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    if op == processing::Operation::Anvil {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref().and_then(processing::Anvil::decode).is_some()
                            })
                            .ok_or("Install an anvil upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::ANVIL_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    processing::execute(world, bag, op, &expected)?;
                    // All source and destination slots are in the same record.
                    // Retire the old projection before saving and reopening.
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((context.bag, context.tier, processing::PAGE, None, true))
                }
                Destination::StoneSelect(_)
                | Destination::StoneTake(_)
                | Destination::StoneRefill => {
                    let index = processing::stone_index(context.page)
                        .ok_or("Stonecutter menu is no longer active.")?;
                    let (expected, choice) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            let expected = view.selector.as_ref()?.first()?.clone();
                            let choices = view.choices.as_ref()?;
                            let choice = match destination {
                                Destination::StoneSelect(i) => Some(choices.get(i)?.clone()),
                                Destination::StoneTake(_) => Some(
                                    processing::Stonecutter::decode(expected.as_deref()?)?
                                        .preview(choices)?
                                        .clone(),
                                ),
                                Destination::StoneRefill => None,
                                _ => unreachable!(),
                            };
                            Some((expected, choice))
                        })
                        .ok_or("Stonecutting recipe is no longer available.")?;
                    let target = match destination {
                        Destination::StoneTake(target) => target.for_recipe(&expected),
                        _ => processing::OutputTarget::Backpack,
                    };
                    let mut delivery = recipe_output::Delivery::prepare(
                        world, entity, context, &mut store, target, false,
                    )?;
                    let mut sources = processing::RefillSources::for_menu(world, &store, context);
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_stone(
                        world,
                        bag,
                        &mut sources,
                        &mut delivery.output(),
                        index,
                        &expected,
                        choice.as_ref(),
                        matches!(destination, Destination::StoneTake(_)),
                        host.menus.gamemaster(&player),
                    )?;
                    sources.apply(&mut store);
                    let needs_save = delivery.commit(world, entity, &store)?;
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        needs_save,
                    ))
                }
                Destination::SmithTake(target) => {
                    let index = processing::smith_index(context.page)
                        .ok_or("Smithing menu is no longer active.")?;
                    let (expected, preview) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            Some((
                                view.selector.as_ref()?.first()?.clone(),
                                view.choices.as_ref()?.first()?.clone(),
                            ))
                        })
                        .ok_or("Smithing result is no longer available.")?;
                    let mut delivery = recipe_output::Delivery::prepare(
                        world,
                        entity,
                        context,
                        &mut store,
                        target.for_recipe(&expected),
                        false,
                    )?;
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_smith(
                        world,
                        bag,
                        &mut delivery.output(),
                        index,
                        &expected,
                        &preview,
                    )?;
                    let needs_save = delivery.commit(world, entity, &store)?;
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        needs_save,
                    ))
                }
                Destination::CraftTake(_) | Destination::CraftRefill | Destination::CraftNext => {
                    let index = processing::craft_index(context.page)
                        .ok_or("Crafting menu is no longer active.")?;
                    let (expected, preview) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            let expected = view.selector.as_ref()?.first()?.clone();
                            let preview = if matches!(
                                destination,
                                Destination::CraftTake(_) | Destination::CraftNext
                            ) {
                                Some(view.choices.as_ref()?.first()?.clone())
                            } else {
                                None
                            };
                            Some((expected, preview))
                        })
                        .ok_or("Crafting result is no longer available.")?;
                    let target = match destination {
                        Destination::CraftTake(target) => target.for_recipe(&expected),
                        _ => processing::OutputTarget::Backpack,
                    };
                    let player_refill = matches!(destination, Destination::CraftTake(_))
                        && expected
                            .as_deref()
                            .and_then(processing::CraftGrid::decode)
                            .is_some_and(|grid| grid.refill);
                    let mut delivery = recipe_output::Delivery::prepare(
                        world,
                        entity,
                        context,
                        &mut store,
                        target,
                        player_refill,
                    )?;
                    let mut sources = processing::RefillSources::for_menu(world, &store, context);
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_grid(
                        world,
                        bag,
                        &mut delivery.output(),
                        &mut sources,
                        index,
                        &expected,
                        preview.as_ref(),
                        matches!(destination, Destination::CraftNext),
                        host.menus.gamemaster(&player),
                    )?;
                    sources.apply(&mut store);
                    let needs_save = delivery.commit(world, entity, &store)?;
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        needs_save,
                    ))
                }
                Destination::RecipeShift => {
                    let index = processing::recipe_index(context.page)
                        .ok_or("Recipe menu is no longer active.")?;
                    let expected =
                        displayed_child(context, 0).ok_or("Recipe menu is no longer active.")?;
                    let raw = store
                        .recipe_upgrade_mut(context, index)
                        .filter(|raw| same_stack(&Some((*raw).clone()), &expected))
                        .ok_or("Recipe upgrade changed.")?;
                    *raw = processing::flip_shift_destination(raw)
                        .ok_or("Recipe settings could not be saved.")?;
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        true,
                    ))
                }
                Destination::AnvilTake(target) => {
                    let index = processing::anvil_index(context.page)
                        .ok_or("Anvil menu is no longer active.")?;
                    let (expected, preview) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            Some((
                                view.selector.as_ref()?.first()?.clone(),
                                view.anvil_preview.clone()?,
                            ))
                        })
                        .ok_or("Anvil result is no longer available.")?;
                    let target = target.for_recipe(&expected);
                    let mut delivery = recipe_output::Delivery::prepare(
                        world, entity, context, &mut store, target, true,
                    )?;
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_anvil(
                        player,
                        bag,
                        &mut delivery.output(),
                        index,
                        &expected,
                        &preview,
                        host.menus.gamemaster(&player),
                    )?;
                    delivery
                        .settle(world, entity, &store, Some(preview.levels))
                        .map_err(|_| "Anvil failed: levels, carrier, or destination changed.")?;
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        false,
                    ))
                }
                Destination::Parent => {
                    let Some(parent) = context.parent else {
                        return Err("Nested backpack parent is no longer available.");
                    };
                    Ok((
                        parent.bag,
                        parent.tier,
                        (parent.slot / PAGE_SIZE) as u8,
                        None,
                        false,
                    ))
                }
                Destination::Child(slot) | Destination::HoveredChild(slot, _) => {
                    let expected = displayed_child(context, slot)
                        .ok_or("Nested backpack selector is no longer active.")?;
                    if let Destination::HoveredChild(_, fingerprint) = destination
                        && stack_fingerprint(&expected) != fingerprint
                    {
                        return Err("Hovered backpack changed. Try again.");
                    }
                    let (id, tier, parent, initialized) =
                        store.select_child(context, slot, &expected)?;
                    if carries_id(world, entity, id)
                        || !no_foreign_carrier(world, Some(entity), id)
                        || host.transfers.snapshot(entity).is_none_or(|snapshot| {
                            stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
                        })
                    {
                        return Err("Nested backpack carrier is duplicated or unavailable.");
                    }
                    Ok((id, tier, 0, Some(parent), initialized))
                }
            }
        }
    })();
    let (bag_id, tier, page, parent, initialized) = match selected {
        Ok(selected) => selected,
        Err(message) => {
            drop(store_lock);
            player.action_bar(message);
            return false;
        }
    };
    if placed.is_none()
        && let Some(message) = store.lockout(bag_id, tier, parent)
    {
        drop(store_lock);
        player.action_bar(message);
        return false;
    }
    let template_view = match request {
        OpenRequest::From {
            destination: Destination::Templates(view),
            ..
        } => Some(view),
        _ => None,
    };
    let selector = (SELECTOR..SELECTOR + UPGRADES).contains(&page);
    let catcher_page = mob_catcher::menu_page(page);
    let choice_page = processing::is_choice_page(page);
    let anvil_slot = processing::anvil_index(page);
    let craft_slot = processing::craft_index(page);
    let stone_slot = processing::stone_index(page);
    let smith_slot = processing::smith_index(page);
    let cooking_kind = processing::cooking_page_kind(page);
    let smelting_page = cooking_kind.is_some();
    let jukebox_index = jukebox_slot(page);
    let tank_slot = tank::index(page);
    let battery_slot = battery::index(page);
    let xp_slot = xp::index(page);
    let pump_slot = pump::index(page);
    let filter_slot = filter_page_slot(page);
    let storage_page = if selector {
        page - SELECTOR
    } else if page == processing::PAGE || choice_page || catcher_page.is_some() {
        0
    } else if filter_slot.is_some() {
        UPGRADES
    } else if (MEMORY_PAGE..MEMORY_PAGE + UPGRADES).contains(&page) {
        page - MEMORY_PAGE
    } else if (NOSORT_PAGE..NOSORT_PAGE + UPGRADES).contains(&page) {
        page - NOSORT_PAGE
    } else if (DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&page) {
        page - DISPLAY_PAGE
    } else {
        page
    };
    if page > UPGRADES
        && template_view.is_none()
        && !selector
        && page != processing::PAGE
        && !choice_page
        && catcher_page.is_none()
        && anvil_slot.is_none()
        && craft_slot.is_none()
        && stone_slot.is_none()
        && smith_slot.is_none()
        && !smelting_page
        && filter_slot.is_none()
        && jukebox_index.is_none()
        && tank_slot.is_none()
        && battery_slot.is_none()
        && xp_slot.is_none()
        && pump_slot.is_none()
        && !(MEMORY_PAGE..NOSORT_PAGE + UPGRADES).contains(&page)
        && !(DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&page)
    {
        return false;
    }
    let link = store.group_view(bag_id, tier);
    let parent_link = parent.and_then(|parent| parent.link);
    if link.is_some() || parent_link.is_some() {
        let Ok(views) = ACTIVE.lock() else {
            return false;
        };
        if views.values().any(|view| {
            let context = view.context;
            [link, parent_link].into_iter().flatten().any(|bank| {
                store.view_uses_bank(context, bank.canonical)
                    && store.valid_context(context)
                    && ((context.owner != owner && parent.is_some() && link.is_some())
                        || (context.root().0 != root_id
                            && (linked_live_page(page) || linked_live_page(context.page))))
            })
        }) {
            return false;
        }
    }

    let owner_templates = template_view
        .and_then(|_| store.templates.get(&templates::player_key(owner.uuid)))
        .cloned()
        .unwrap_or_default();
    let canonical = store.canonical(bag_id);
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return false;
    };
    if catcher_page.is_some() && (canonical != bag_id || !mob_catcher::installed(&bag.upgrades)) {
        return false;
    }
    let tier = if canonical != bag_id { bag.tier } else { tier };
    let previous_layout = (bag.tier, bag.items.len(), bag.upgrades.len());
    if (page == processing::PAGE || choice_page)
        && (parent.is_some() || link.is_some() || !processing::enabled(bag))
    {
        drop(store_lock);
        player.action_bar("Install a supported processing upgrade first.");
        return false;
    }
    if smelting_page && processing::Smelting::on_page(bag, page).is_none() {
        return false;
    }
    if selector && (parent.is_some() || !bag.has_inception()) {
        drop(store_lock);
        player.action_bar("Nested backpack selector requires a parent with Inception.");
        return false;
    }
    if !bag.grow(tier)
        || (template_view.is_none()
            && jukebox_index.is_none()
            && tank_slot.is_none()
            && battery_slot.is_none()
            && xp_slot.is_none()
            && pump_slot.is_none()
            && anvil_slot.is_none()
            && craft_slot.is_none()
            && stone_slot.is_none()
            && smith_slot.is_none()
            && !smelting_page
            && bag.count(storage_page) == 0)
    {
        drop(store_lock);
        player.action_bar("Backpack storage page is no longer available. Reopen the backpack.");
        return false;
    }
    let grew = previous_layout != (bag.tier, bag.items.len(), bag.upgrades.len());
    let compacted = guest_holder.is_none()
        && link.is_none()
        && (page < UPGRADES || page == processing::PAGE)
        && (processing::filtered_void(bag) | processing::automatic_compaction(world, bag));
    let bag = bag.clone();
    let logged =
        matches!(
            request,
            OpenRequest::Root { .. } | OpenRequest::Placed { .. }
        ) && recovery::remember(world, &mut store, entity, root_id, root_tier, player.name());
    if (grew || initialized || compacted || logged) && !write(world, &store) {
        drop(store_lock);
        player.action_bar("Backpack storage could not be saved.");
        return false;
    }
    let jukebox_state = jukebox_index
        .and_then(|index| jukebox::Jukebox::load(bag.upgrades.get(index)?.as_deref()?));
    let anvil_state = anvil_slot
        .and_then(|index| processing::Anvil::decode(bag.upgrades.get(index)?.as_deref()?));
    let anvil_preview = anvil_state.as_ref().and_then(|state| state.preview(player));
    let craft_state = craft_slot
        .and_then(|index| processing::CraftGrid::decode(bag.upgrades.get(index)?.as_deref()?));
    let craft_choices = craft_state.as_ref().and_then(|state| state.previews(world));
    let craft_preview = craft_state.as_ref().and_then(|state| {
        let choices = craft_choices.as_ref()?;
        choices.get(state.selected_index(choices)).cloned()
    });
    let smith_state = smith_slot
        .and_then(|index| processing::Smithing::decode(bag.upgrades.get(index)?.as_deref()?));
    let smith_preview = smith_state.as_ref().and_then(|state| state.preview(world));
    let stone_state = stone_slot
        .and_then(|index| processing::Stonecutter::decode(bag.upgrades.get(index)?.as_deref()?));
    let stone_choices = stone_state.as_ref().map(|state| state.choices(world));
    let stone_preview = stone_state
        .as_ref()
        .and_then(|state| state.preview(stone_choices.as_deref()?));
    let smelting_state = smelting_page
        .then(|| processing::Smelting::on_page(&bag, page))
        .flatten();
    let tank_state =
        tank_slot.and_then(|index| tank::Tank::decode(bag.upgrades.get(index)?.as_deref()?));
    let battery_state = battery_slot
        .and_then(|index| battery::Battery::decode(bag.upgrades.get(index)?.as_deref()?));
    let xp_state = xp_slot.and_then(|index| xp::Pump::decode(bag.upgrades.get(index)?.as_deref()?));
    let pump_state = pump_slot.and_then(|index| {
        let raw = bag.upgrades.get(index)?.as_deref()?;
        Some((pump::Pump::decode(raw)?, pump::Pump::advanced(raw)))
    });
    if xp_slot.is_some() && xp_state.is_none() {
        return false;
    }
    if pump_slot.is_some() && pump_state.is_none() {
        return false;
    }
    let contents = if template_view.is_some()
        || xp_slot.is_some()
        || pump_slot.is_some()
        || catcher_page.is_some()
    {
        &[][..]
    } else if let Some((_, state)) = &smelting_state {
        state.slots.as_slice()
    } else if smith_slot.is_some() {
        let Some(state) = &smith_state else {
            return false;
        };
        state.slots.as_slice()
    } else if stone_slot.is_some() {
        let Some(state) = &stone_state else {
            return false;
        };
        std::slice::from_ref(&state.input)
    } else if craft_slot.is_some() {
        let Some(state) = &craft_state else {
            return false;
        };
        state.slots.as_slice()
    } else if anvil_slot.is_some() {
        let Some(state) = &anvil_state else {
            return false;
        };
        state.slots.as_slice()
    } else if battery_slot.is_some() {
        let Some(state) = &battery_state else {
            return false;
        };
        state.slots.as_slice()
    } else if tank_slot.is_some() {
        let Some(state) = &tank_state else {
            return false;
        };
        state.slots.as_slice()
    } else if jukebox_index.is_some() {
        let Some(state) = &jukebox_state else {
            return false;
        };
        state.discs.as_slice()
    } else {
        let Some(contents) = bag.page(storage_page) else {
            return false;
        };
        contents
    };
    let filter = if let Some(slot) = filter_slot {
        let Some(raw) = bag.upgrades.get(slot).and_then(|s| s.as_deref()) else {
            return false;
        };
        let Some(settings) = filters::Filter::read(raw) else {
            return false;
        };
        let Some(kind) = filters::kind(raw) else {
            return false;
        };
        if void_fluid_slot(page).is_some() && kind.0 != filters::Kind::Void {
            return false;
        }
        if alchemy::page_start(page) > 0
            && (kind.0 != filters::Kind::Alchemy
                || alchemy::page_start(page) >= settings.templates.len())
        {
            return false;
        }
        Some((raw, settings, kind))
    } else {
        None
    };
    let choices = if choice_page {
        Some(processing::choices(world, &bag, page).unwrap_or_default())
    } else {
        None
    };
    let ctx = Context {
        bag: bag_id,
        owner,
        tier,
        page,
        menu: NEXT_MENU.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        slots: contents.len(),
        inception: bag.has_inception(),
        infinity: bag.infinity(),
        admin: host.menus.gamemaster(&player),
        parent,
        link,
        placed,
        guest_holder,
    };
    let Ok(mut context) = serde_json::to_value(ctx) else {
        return false;
    };
    context["base_slot_limit"] = serde_json::json!(stack_effects::base_limit(&bag.upgrades));
    let Ok(context) = serde_json::to_vec(&context) else {
        return false;
    };
    let mut access = vec![
        Access {
            take: false,
            insert: false
        };
        SLOTS
    ];
    let mut stacks = vec![None; SLOTS];
    let mut controls = Vec::new();
    let template_screen = if let Some(view) = template_view {
        let remember_search = ctx.guest_holder.is_none().then(|| {
            bag.settings
                .search
                .remembers(|| templates::remember_for(world, ctx.owner.uuid))
        });
        let Some(screen) = templates::Screen::new(view, &owner_templates, &bag, remember_search)
        else {
            return false;
        };
        Some(screen)
    } else {
        None
    };
    if let Some(screen) = &template_screen {
        screen.draw(
            &bag.items,
            &mut stacks,
            &mut controls,
            ctx.guest_holder.is_none() && sophisticated_template_data::supports_export(),
        );
    } else if let Some(choices) = &choices {
        for (slot, choice) in choices.iter().enumerate() {
            stacks[slot] = Some(choice.result.clone());
            controls.push(Control {
                slot: slot as u8,
                tag: processing::CHOICE_TAG + slot as u64,
            });
        }
    } else if let Some((_, settings, (kind, advanced, _))) = &filter {
        for (index, template) in settings.templates.iter().enumerate() {
            if *kind == filters::Kind::Alchemy {
                let start = alchemy::page_start(page);
                if !(start..start + alchemy::PAGE_SLOTS).contains(&index) {
                    continue;
                }
            }
            let slot = filters::menu_slot(*kind, *advanced, settings.templates.len(), index, false);
            stacks[slot] = if void_fluid_slot(page).is_some() {
                settings.void_fluids[index].as_ref().and_then(|fluid| {
                    let label = if fluid.components.is_empty() {
                        fluid.id.clone()
                    } else {
                        format!("{} (component-specific)", fluid.id)
                    };
                    linked::control_icon("minecraft:water_bucket", &label)
                })
            } else {
                template.clone()
            }
            .or_else(|| marker("minecraft:gray_stained_glass_pane"));
            if *kind != filters::Kind::Deposit || !settings.storage {
                controls.push(Control {
                    slot: slot as u8,
                    tag: GHOST + index as u64,
                });
            }
        }
    } else if let Some((memory, storage_page)) = ctx.settings_page() {
        for (slot, raw) in contents.iter().enumerate() {
            let index = usize::from(storage_page) * PAGE_SIZE + slot;
            if ctx.display_page() {
                let selected = bag.settings.display.slot == Some(index);
                stacks[slot] = if selected {
                    linked::control_icon(
                        raw.as_ref()
                            .and_then(|r| item_id(r))
                            .as_deref()
                            .unwrap_or("minecraft:lime_stained_glass_pane"),
                        "Displayed slot",
                    )
                } else {
                    raw.clone()
                        .or_else(|| marker("minecraft:gray_stained_glass_pane"))
                };
                controls.push(Control {
                    slot: slot as u8,
                    tag: DISPLAY_SLOT + slot as u64,
                });
                continue;
            }
            stacks[slot] = if memory {
                bag.settings
                    .memory
                    .get(&index)
                    .cloned()
                    .or_else(|| raw.clone())
            } else {
                use sophisticated_template_data::{SlotImage, no_sort_sample};
                let color = bag.settings.no_sort_color;
                let selected = bag.settings.no_sort.contains(&index).then_some(color);
                if let Some(raw) = raw {
                    no_sort_sample(raw, selected, SlotImage::Item).or_else(|| Some(raw.clone()))
                } else if let Some(selected) = selected {
                    marker(&format!("minecraft:{}_stained_glass_pane", color.name()))
                        .and_then(|raw| no_sort_sample(&raw, Some(selected), SlotImage::Empty))
                } else {
                    None
                }
            };
            if stacks[slot].is_none() {
                stacks[slot] = marker("minecraft:gray_stained_glass_pane");
            }
            controls.push(Control {
                slot: slot as u8,
                tag: (if memory { MEMORY_TOGGLE } else { NOSORT_TOGGLE }) + slot as u64,
            });
        }
    } else if craft_slot.is_some() {
        for (i, slot) in processing::GRID_SLOTS.into_iter().enumerate() {
            access[slot] = Access {
                take: true,
                insert: true,
            };
            stacks[slot] = contents[i].clone();
        }
    } else if jukebox_index.is_some() {
        for (i, slot) in jukebox::menu_slots(ctx.slots).enumerate() {
            access[slot] = Access {
                take: true,
                insert: true,
            };
            stacks[slot] = contents[i].clone();
        }
    } else if selector {
        for (slot, raw) in contents.iter().enumerate() {
            if let Some(id) = raw.as_deref().and_then(item_id)
                && crate::tier(&id).is_some()
            {
                stacks[slot] = marker(&id);
                controls.push(Control {
                    slot: slot as u8,
                    tag: OPEN_CHILD + slot as u64,
                });
            }
        }
    } else {
        access[..ctx.slots].fill(Access {
            take: true,
            insert: true,
        });
        stacks[..ctx.slots].clone_from_slice(contents);
    }
    if smelting_page {
        access[2].insert = false;
    }
    let mut control = |slot: u8, target: u64, icon: &str| {
        controls.push(Control { slot, tag: target });
        stacks[usize::from(slot)] = match target {
            linked::LINK => linked::control_icon(icon, "Bind or link using slot 1"),
            linked::CLEAR => linked::control_icon(icon, "Clear linker in slot 1"),
            linked::UNLINK => linked::control_icon(icon, "Detach this secondary backpack"),
            VOID_FLUID_TOGGLE => linked::control_icon(
                icon,
                if void_fluid_slot(page).is_some() {
                    "Item filters"
                } else {
                    "Fluid filters"
                },
            ),
            DISPLAY_ROTATE_LEFT => linked::control_icon(icon, "Rotate display counterclockwise"),
            DISPLAY_ROTATE_RIGHT => linked::control_icon(icon, "Rotate display clockwise"),
            DISPLAY_DEPTH_DOWN => linked::control_icon(icon, "Decrease display depth"),
            DISPLAY_DEPTH_UP => linked::control_icon(icon, "Increase display depth"),
            DISPLAY_DEPTH_RESET => linked::control_icon(icon, "Reset display depth"),
            DISPLAY_COLOR => linked::control_icon(icon, "Cycle display selection color"),
            NOSORT_COLOR => {
                use sophisticated_template_data::{SlotImage, no_sort_sample};
                let color = bag.settings.no_sort_color;
                linked::control_icon(
                    icon,
                    &format!(
                        "No Sort color: {} (left: next, right: previous)",
                        color.name().replace('_', " ")
                    ),
                )
                .and_then(|raw| no_sort_sample(&raw, Some(color), SlotImage::Swatch))
            }
            tag if (u64::from(DISPLAY_PAGE)..u64::from(DISPLAY_PAGE + UPGRADES)).contains(&tag) => {
                linked::control_icon(icon, "Item display settings")
            }
            inception::TOGGLE => linked::control_icon(
                icon,
                if inception::active(&bag) {
                    "Inception automation enabled - click to disable"
                } else {
                    "Inception automation disabled - click to enable"
                },
            ),
            SORT_MODE => linked::control_icon(
                icon,
                &format!(
                    "Sort by {} - click to change",
                    bag.settings.sort_mode.label()
                ),
            ),
            SORT_COUNT => {
                linked::control_icon(icon, &format!("Sort by {}", bag.settings.sort_mode.label()))
            }
            tag if (tool_swapper::TOGGLE..tool_swapper::TOGGLE + u64::from(MAX_UPGRADES))
                .contains(&tag) =>
            {
                linked::control_icon(
                    icon,
                    if icon == "minecraft:lime_dye" {
                        "Tool Swapper active - click to pause"
                    } else {
                        "Tool Swapper paused - click to resume"
                    },
                )
            }
            _ => marker(icon),
        };
    };
    if let Some(catcher_page) = catcher_page {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        if catcher_page > 0 {
            control(48, u64::from(page - 1), "minecraft:arrow");
        }
        if !mob_catcher::menu_mobs(&bag, catcher_page + 1).is_empty() {
            control(50, u64::from(page + 1), "minecraft:arrow");
        }
    } else if choice_page {
        control(45, u64::from(processing::PAGE), "minecraft:arrow");
    } else if anvil_slot.is_some()
        || craft_slot.is_some()
        || stone_slot.is_some()
        || smith_slot.is_some()
        || smelting_page
    {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
    } else if let Some((_, _, (filters::Kind::Alchemy, _, _))) = &filter {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
    } else if let Some((_, settings, (kind, advanced, _))) = &filter {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        control(
            46,
            FILTER_ENABLED,
            if settings.enabled {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
        );
        if *kind != filters::Kind::Refill {
            control(
                47,
                FILTER_MODE,
                if settings.storage {
                    "minecraft:chest"
                } else if settings.allow {
                    "minecraft:green_wool"
                } else {
                    "minecraft:red_wool"
                },
            );
        }
        if *kind == filters::Kind::Io {
            control(
                48,
                FILTER_DIRECTION,
                match settings.direction {
                    filters::Direction::Both => "minecraft:hopper",
                    filters::Direction::Input => "minecraft:dropper",
                    filters::Direction::Output => "minecraft:dispenser",
                },
            );
        }
        if *kind == filters::Kind::Compacting {
            control(
                48,
                COMPACT_NON_REVERSIBLE,
                if settings.compact_non_reversible {
                    "minecraft:bricks"
                } else {
                    "minecraft:iron_block"
                },
            );
            control(
                52,
                COMPACT_IN_GUI,
                if settings.compact_in_gui {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
            );
        }
        if *kind == filters::Kind::Void {
            control(53, VOID_FLUID_TOGGLE, "minecraft:water_bucket");
            control(
                48,
                VOID_MODE,
                match settings.void_mode {
                    filters::VoidMode::Always => "minecraft:lava_bucket",
                    filters::VoidMode::SlotOverflow => "minecraft:hopper",
                    filters::VoidMode::StorageOverflow => "minecraft:chest",
                },
            );
            control(
                52,
                VOID_IN_GUI,
                if settings.void_in_gui {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
            );
        }
        if *kind == filters::Kind::Feeding && *advanced {
            control(
                48,
                FEEDING_HUNGER,
                match settings.feeding.level {
                    player_upgrades::HungerLevel::Any => "minecraft:apple",
                    player_upgrades::HungerLevel::Half => "minecraft:bread",
                    player_upgrades::HungerLevel::Full => "minecraft:cooked_beef",
                },
            );
            control(
                52,
                FEEDING_HURT,
                if settings.feeding.immediate_when_hurt {
                    "minecraft:golden_apple"
                } else {
                    "minecraft:gray_dye"
                },
            );
        }
        if *advanced && *kind != filters::Kind::Refill {
            control(
                49,
                FILTER_PRIMARY,
                match settings.primary {
                    filters::Primary::Item => "minecraft:iron_ingot",
                    filters::Primary::Mod => "minecraft:compass",
                    filters::Primary::Tags => "minecraft:name_tag",
                },
            );
            control(
                50,
                FILTER_DAMAGE,
                if settings.durability {
                    "minecraft:iron_pickaxe"
                } else {
                    "minecraft:stick"
                },
            );
            control(
                51,
                FILTER_COMPONENTS,
                if settings.components {
                    "minecraft:enchanted_book"
                } else {
                    "minecraft:book"
                },
            );
            if settings.primary == filters::Primary::Tags {
                control(32, FILTER_TAG_ADD, "minecraft:name_tag");
                control(33, FILTER_TAG_REMOVE, "minecraft:shears");
                control(
                    34,
                    FILTER_ANY_TAG,
                    if settings.any_tag {
                        "minecraft:lever"
                    } else {
                        "minecraft:repeater"
                    },
                );
            }
        }
        if *advanced && *kind == filters::Kind::Refill {
            control(
                52,
                FILTER_BLOCK_PICK,
                if settings.block_pick {
                    "minecraft:grass_block"
                } else {
                    "minecraft:dirt"
                },
            );
            for (slot, template) in settings.templates.iter().enumerate() {
                if template.is_some() {
                    control(
                        filters::menu_slot(*kind, *advanced, settings.templates.len(), slot, true)
                            as u8,
                        FILTER_TARGET + slot as u64,
                        "minecraft:target",
                    );
                }
            }
        }
    } else if let Some((memory, storage_page)) = ctx.settings_page() {
        control(45, u64::from(storage_page), "minecraft:arrow");
        if !ctx.display_page() {
            control(
                52,
                u64::from(DISPLAY_PAGE + storage_page),
                "minecraft:item_frame",
            );
        }
        if ctx.display_page() {
            control(46, DISPLAY_ROTATE_LEFT, "minecraft:arrow");
            control(47, DISPLAY_ROTATE_RIGHT, "minecraft:arrow");
            control(48, DISPLAY_DEPTH_DOWN, "minecraft:stone_button");
            control(49, DISPLAY_DEPTH_UP, "minecraft:stone_button");
            control(50, DISPLAY_DEPTH_RESET, "minecraft:barrier");
            control(51, DISPLAY_COLOR, "minecraft:red_dye");
        } else if memory {
            control(
                49,
                MEMORY_COMPONENTS,
                if bag.settings.ignore_components {
                    "minecraft:book"
                } else {
                    "minecraft:enchanted_book"
                },
            );
        } else {
            control(49, SORT_MODE, "minecraft:comparator");
            if guest_holder.is_none() {
                let dye = bag.settings.no_sort_color.name();
                control(
                    NOSORT_COLOR_SLOT,
                    NOSORT_COLOR,
                    &format!("minecraft:{dye}_dye"),
                );
            }
        }
    } else if template_screen.is_some() {
        // The template screen supplies its own controls.
    } else if selector {
        control(45, u64::from(storage_page), "minecraft:arrow");
    } else if tank_slot.is_some()
        || battery_slot.is_some()
        || xp_slot.is_some()
        || pump_slot.is_some()
    {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        if tank_slot.is_some() {
            control(13, tank::EXCHANGE, "minecraft:glass_bottle");
        }
    } else if page == processing::PAGE || page == UPGRADES {
        control(45, 0, "minecraft:arrow");
        if page == UPGRADES {
            if parent.is_none() && (link.is_none() || guest_holder.is_none()) && bag.has_inception()
            {
                control(
                    51,
                    inception::TOGGLE,
                    if inception::active(&bag) {
                        "minecraft:lime_dye"
                    } else {
                        "minecraft:gray_dye"
                    },
                );
            }
            for (slot, raw) in bag.upgrades.iter().enumerate() {
                if link.is_none()
                    && let Some(enabled) = raw.as_deref().and_then(tool_swapper::upgrade_enabled)
                {
                    control(
                        MAX_UPGRADES * 3 + slot as u8,
                        tool_swapper::TOGGLE + slot as u64,
                        if enabled {
                            "minecraft:lime_dye"
                        } else {
                            "minecraft:gray_dye"
                        },
                    );
                }
                if parent.is_none()
                    && (link.is_none() || guest_holder.is_none())
                    && inception::inventories_enabled()
                    && inception::active(&bag)
                    && raw.as_deref().is_some_and(is_inception)
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        inception::ORDER,
                        if inception::children_first(&bag) {
                            "minecraft:bundle"
                        } else {
                            "minecraft:chest"
                        },
                    );
                } else if canonical == bag_id && parent.is_none() && sleeping::upgrade(raw) {
                    control(
                        MAX_UPGRADES + slot as u8,
                        sleeping::TOGGLE,
                        "minecraft:red_bed",
                    );
                } else if canonical == bag_id && mob_catcher::installed(std::slice::from_ref(raw)) {
                    control(
                        MAX_UPGRADES + slot as u8,
                        u64::from(mob_catcher::MENU),
                        "minecraft:name_tag",
                    );
                } else if raw.as_deref().and_then(tank::Tank::decode).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        TANK_OPEN + slot as u64,
                        "minecraft:bucket",
                    );
                } else if raw.as_deref().and_then(battery::Battery::decode).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        BATTERY_OPEN + slot as u64,
                        "minecraft:redstone",
                    );
                } else if (parent.is_none() || link.is_none() || guest_linked_child(ctx))
                    && raw.as_deref().and_then(xp::Pump::decode).is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        XP_OPEN + slot as u64,
                        "minecraft:experience_bottle",
                    );
                } else if (parent.is_none() || link.is_none())
                    && raw.as_deref().and_then(pump::Pump::decode).is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        pump::OPEN + slot as u64,
                        "minecraft:bucket",
                    );
                } else if raw.as_deref().and_then(processing::Anvil::decode).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::ANVIL_OPEN + slot as u64,
                        "minecraft:anvil",
                    );
                } else if raw
                    .as_deref()
                    .and_then(processing::CraftGrid::decode)
                    .is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::CRAFT_OPEN + slot as u64,
                        "minecraft:crafting_table",
                    );
                } else if raw
                    .as_deref()
                    .and_then(processing::Stonecutter::decode)
                    .is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::STONE_OPEN + slot as u64,
                        "minecraft:stonecutter",
                    );
                } else if raw
                    .as_deref()
                    .and_then(processing::Smithing::decode)
                    .is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::SMITH_OPEN + slot as u64,
                        "minecraft:smithing_table",
                    );
                } else if let Some(kind) = raw.as_deref().and_then(processing::slot_cooking_kind)
                    && raw
                        .as_deref()
                        .and_then(processing::Smelting::decode)
                        .is_some()
                {
                    let (page, _, icon) = processing::cooking_tab(kind);
                    control(MAX_UPGRADES + slot as u8, u64::from(page), icon);
                } else if raw.as_deref().and_then(jukebox::capacity).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        u64::from(JUKEBOX_PAGE) + slot as u64,
                        "minecraft:jukebox",
                    );
                }
            }
        }
        for (slot, raw) in contents.iter().enumerate() {
            if raw.as_deref().and_then(filters::kind).is_some() {
                control(
                    (usize::from(MAX_UPGRADES) * 2 + slot) as u8,
                    u64::from(FILTER_PAGE) + slot as u64,
                    "minecraft:comparator",
                );
            }
        }
    } else if jukebox_index.is_some() {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        control(49, JUKEBOX_PLAY, "minecraft:music_disc_cat");
        control(51, JUKEBOX_STOP, "minecraft:barrier");
        if let Some(state) = &jukebox_state
            && jukebox_index
                .and_then(|index| bag.upgrades.get(index)?.as_deref())
                .is_some_and(jukebox::advanced)
        {
            control(48, JUKEBOX_PREVIOUS, "minecraft:spectral_arrow");
            control(50, JUKEBOX_NEXT, "minecraft:arrow");
            control(
                52,
                JUKEBOX_SHUFFLE,
                if state.shuffle {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
            );
            control(
                53,
                JUKEBOX_REPEAT,
                match state.repeat {
                    jukebox::RepeatMode::Off => "minecraft:gray_dye",
                    jukebox::RepeatMode::All => "minecraft:lime_dye",
                    jukebox::RepeatMode::One => "minecraft:yellow_dye",
                },
            );
        }
    } else {
        let matched = search_pages::ordinary_context(ctx)
            .then(|| search_pages::remembered(&bag, world, owner))
            .flatten();
        let previous = matched.as_ref().map_or_else(
            || page.checked_sub(1),
            |pages| pages.iter().copied().rev().find(|&p| p < page),
        );
        let next = matched.as_ref().map_or_else(
            || (page + 1 < UPGRADES && bag.count(page + 1) > 0).then_some(page + 1),
            |pages| pages.iter().copied().find(|&p| p > page),
        );
        if let Some(previous) = previous {
            control(45, u64::from(previous), "minecraft:arrow");
        }
        if let Some(next) = next {
            control(53, u64::from(next), "minecraft:arrow");
        }
        if !bag.upgrades.is_empty() {
            control(49, u64::from(UPGRADES), "minecraft:smithing_table");
        }
        control(50, u64::from(MEMORY_PAGE + page), "minecraft:book");
        control(51, u64::from(NOSORT_PAGE + page), "minecraft:barrier");
        if ctx.infinity == 0 {
            control(52, SORT_COUNT, "minecraft:comparator");
        }
        if page == 0 && parent.is_none() && link.is_none() && processing::enabled(&bag) {
            control(48, u64::from(processing::PAGE), "minecraft:crafting_table");
        }
        if ctx.inception && parent.is_none() {
            control(47, u64::from(SELECTOR + page), "minecraft:bundle");
        }
    }
    if parent.is_some()
        && !workstation_page(page)
        && catcher_page.is_none()
        && filter.is_none()
        && ctx.settings_page().is_none()
        && template_screen.is_none()
        && tank_slot.is_none()
        && battery_slot.is_none()
        && xp_slot.is_none()
        && pump_slot.is_none()
    {
        control(47, RETURN_PARENT, "minecraft:arrow");
    }
    if parent.is_none() && page == 0 {
        control(45, linked::LINK, linked::LINKER);
        control(46, linked::CLEAR, "minecraft:grindstone");
        if link.is_some_and(|view| view.canonical != bag_id) {
            control(48, linked::UNLINK, "minecraft:shears");
        }
    }
    if let Some((memory, _)) = ctx.settings_page().filter(|_| !ctx.display_page()) {
        let (select, clear) = if memory {
            ("Remember all occupied slots", "Clear all remembered slots")
        } else {
            (
                "Exclude all slots from sorting",
                "Include all slots in sorting",
            )
        };
        for (slot, tag, item, label) in [
            (46, SETTINGS_SELECT_ALL, "minecraft:lime_dye", select),
            (47, SETTINGS_CLEAR_ALL, "minecraft:red_dye", clear),
        ] {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, label);
        }
    }
    if ctx.settings_page().is_some() && !ctx.display_page() {
        controls.push(Control {
            slot: 48,
            tag: templates::OPEN,
        });
        stacks[48] = processing::icon("minecraft:bookshelf", "Personal settings templates");
    }
    if guest_holder.is_some() {
        for control in &controls {
            if guest_navigation(ctx, control.tag, false).is_none()
                && !guest_settings_edit(ctx, control.tag)
                && !guest_filter_edit(ctx, control.tag)
                && !guest_cooking_edit(ctx, control.tag)
                && !guest_tank_exchange(ctx, control.tag)
            {
                stacks[usize::from(control.slot)] = None;
            }
        }
        controls.retain(|control| {
            guest_navigation(ctx, control.tag, false).is_some()
                || guest_settings_edit(ctx, control.tag)
                || guest_filter_edit(ctx, control.tag)
                || guest_cooking_edit(ctx, control.tag)
                || guest_tank_exchange(ctx, control.tag)
        });
    } else if ctx.settings_page().is_some()
        && !ctx.display_page()
        && storage_config::allows_opening_other_player_backpacks()
        && parent.is_none()
        && placed.is_none()
    {
        let (icon, label) = if bag.settings.another_player_can_open {
            (
                "minecraft:lime_dye",
                "Allow other players to open this worn backpack",
            )
        } else {
            ("minecraft:gray_dye", "Keep this worn backpack private")
        };
        controls.push(Control {
            slot: 53,
            tag: WORN_SHARING,
        });
        stacks[53] = processing::icon(icon, label);
    }
    if let Some((_, settings, (filters::Kind::Magnet, advanced, _))) = &filter {
        for (slot, tag, item, label) in [
            (
                48,
                MAGNET_ITEMS,
                if settings.magnet.items {
                    "minecraft:hopper"
                } else {
                    "minecraft:gray_dye"
                },
                format!(
                    "Collect items: {} (magnet range: {} blocks)",
                    settings.magnet.items,
                    magnet::range(*advanced)
                ),
            ),
            (
                52,
                MAGNET_XP,
                if settings.magnet.xp {
                    "minecraft:experience_bottle"
                } else {
                    "minecraft:gray_dye"
                },
                format!(
                    "Collect XP: {} (magnet range: {} blocks)",
                    settings.magnet.xp,
                    magnet::range(*advanced)
                ),
            ),
        ] {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
    }
    if let Some((_, settings, (filters::Kind::ToolSwapper, _, _))) = &filter {
        let (mode_icon, mode_label) = match settings.tool_swapper.mode {
            tool_swapper::Mode::Any => ("minecraft:iron_pickaxe", "Swap tools automatically"),
            tool_swapper::Mode::OnlyTools => ("minecraft:iron_sword", "Only swap from swords"),
            tool_swapper::Mode::NoSwap => ("minecraft:gray_dye", "Do not swap tools"),
        };
        for (slot, tag, item, label) in [
            (
                48,
                TOOL_SWAP_WEAPON,
                if settings.tool_swapper.swap_weapon {
                    "minecraft:iron_sword"
                } else {
                    "minecraft:gray_dye"
                },
                if settings.tool_swapper.swap_weapon {
                    "Swap weapon on attack"
                } else {
                    "Do not swap weapon on attack"
                },
            ),
            (52, TOOL_SWAP_MODE, mode_icon, mode_label),
        ] {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, label);
        }
    }
    if let Some((_, settings, (filters::Kind::Alchemy, advanced, _))) = &filter {
        let start = alchemy::page_start(page);
        for (slot, tag, item, label) in
            alchemy::controls(settings, ctx.placed.is_some(), *advanced, start)
        {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
        for (slot, tag) in alchemy::rule_bindings(settings.templates.len(), start) {
            if !controls.iter().any(|control| control.slot == slot) {
                controls.push(Control { slot, tag });
            }
        }
    }
    if page == processing::PAGE {
        for (slot, tag, item, label) in processing::controls(&bag) {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, label);
        }
    }
    if let Some(pump) = xp_state {
        for (slot, tag, item, label) in xp::controls(pump) {
            // The guest can transfer their own points, not change how the wearer is pumped or mended.
            if guest_holder.is_some() && !xp::manual_action(tag) {
                continue;
            }
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
    }
    if let Some((pump, advanced)) = &pump_state {
        for (slot, tag, item, label) in pump.controls(*advanced) {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
    }
    if let Some(choices) = &stone_choices {
        if let Some(state) = &stone_state {
            stacks[1] = processing::icon(
                if state.refill {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
                if state.refill {
                    "Refill input: on"
                } else {
                    "Refill input: off"
                },
            );
            controls.push(Control {
                slot: 1,
                tag: processing::STONE_REFILL,
            });
        }
        // A managed menu keeps its controls until it closes. Reserve result
        // and selection slots even while the corresponding preview is empty.
        for (index, slot) in (3..45).chain(46..49).enumerate() {
            stacks[slot] = choices.get(index).map(|choice| choice.result.clone());
            controls.push(Control {
                slot: slot as u8,
                tag: processing::STONE_SELECT + index as u64,
            });
        }
        stacks[2] = stone_preview.map(|preview| preview.result.clone());
        controls.push(Control {
            slot: 2,
            tag: processing::STONE_TAKE,
        });
    }
    if let Some(state) = &craft_state {
        stacks[14] = processing::icon(
            if state.refill {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
            if state.refill {
                "Refill grid: on"
            } else {
                "Refill grid: off"
            },
        );
        controls.push(Control {
            slot: 14,
            tag: processing::CRAFT_REFILL,
        });
        stacks[13] = craft_preview.as_ref().map(|preview| preview.result.clone());
        controls.push(Control {
            slot: 13,
            tag: processing::CRAFT_TAKE,
        });
        if craft_choices
            .as_ref()
            .is_some_and(|choices| choices.len() > 1)
        {
            stacks[15] = processing::icon("minecraft:arrow", "Next crafting result");
        }
        controls.push(Control {
            slot: 15,
            tag: processing::CRAFT_NEXT,
        });
    }
    if smith_slot.is_some() {
        for (slot, label) in [(9, "Template"), (10, "Base"), (11, "Addition")] {
            stacks[slot] = processing::icon("minecraft:paper", label);
        }
        stacks[4] = smith_preview.as_ref().map(|preview| preview.result.clone());
        controls.push(Control {
            slot: 4,
            tag: processing::SMITH_TAKE,
        });
    }
    if let Some(state) = &anvil_state {
        stacks[2] = anvil_preview.as_ref().map(|preview| preview.result.clone());
        controls.push(Control {
            slot: 2,
            tag: processing::ANVIL_TAKE,
        });
        stacks[4] = processing::icon(
            "minecraft:name_tag",
            &format!(
                "Name: {} | Hold bag: /backpackanvil name {} \"new name\"",
                state.name.as_deref().unwrap_or("(unchanged)"),
                anvil_slot.unwrap_or_default() + 1
            ),
        );
        stacks[6] = processing::icon(
            "minecraft:experience_bottle",
            &anvil_preview.as_ref().map_or_else(
                || "No valid result".into(),
                |preview| match preview.levels {
                    1 => "Cost: 1 level".into(),
                    levels => format!("Cost: {levels} levels"),
                },
            ),
        );
    }
    if let Some(raw) =
        processing::recipe_index(page).and_then(|slot| bag.upgrades.get(slot)?.as_deref())
    {
        let slot = if stone_slot.is_some() { 49 } else { 8 };
        stacks[usize::from(slot)] = processing::icon(
            "minecraft:chest",
            if processing::shift_into_storage(raw) {
                "Shift-click result to backpack"
            } else {
                "Shift-click result to player"
            },
        );
        controls.push(Control {
            slot,
            tag: processing::RECIPE_SHIFT,
        });
    }
    let prefix = if parent.is_some() {
        "Nested "
    } else if let Some(view) = link {
        if view.canonical == bag_id {
            "Primary linked "
        } else {
            "Secondary linked "
        }
    } else {
        ""
    };
    if let Some(auto) = smelting_state
        .as_ref()
        .and_then(|(_, s)| s.automatic.as_ref())
        && let Some(kind) = cooking_kind
    {
        let (input_slots, fuel_slots) = processing::cooking_filter_layout(kind, auto);
        for (slots, filter, base, empty_icon) in [
            (
                input_slots,
                &auto.input,
                processing::COOK_INPUT_GHOST,
                "minecraft:gray_stained_glass_pane",
            ),
            (
                fuel_slots,
                &auto.fuel,
                processing::COOK_FUEL_GHOST,
                "minecraft:orange_stained_glass_pane",
            ),
        ] {
            for (i, (slot, template)) in slots.into_iter().zip(&filter.templates).enumerate() {
                controls.push(Control {
                    slot,
                    tag: base + i as u64,
                });
                stacks[usize::from(slot)] = template.clone().or_else(|| marker(empty_icon));
            }
        }
        for (slot, tag, icon, name) in [
            (
                46,
                527,
                "minecraft:comparator",
                format!(
                    "Input: {}",
                    if auto.input.allow { "Allow" } else { "Block" }
                ),
            ),
            (
                47,
                528,
                "minecraft:compass",
                format!("Input match: {:?}", auto.input.primary),
            ),
            (
                48,
                529,
                "minecraft:iron_pickaxe",
                format!("Match durability: {}", auto.input.durability),
            ),
            (
                49,
                530,
                "minecraft:enchanted_book",
                format!("Match components: {}", auto.input.components),
            ),
            (50, 531, "minecraft:name_tag", "Add held item's tag".into()),
            (51, 532, "minecraft:paper", "Remove last tag".into()),
            (
                52,
                533,
                "minecraft:book",
                format!(
                    "Match {} tags",
                    if auto.input.any_tag { "any" } else { "all" }
                ),
            ),
            (
                53,
                536,
                "minecraft:comparator",
                format!("Fuel: {}", if auto.fuel.allow { "Allow" } else { "Block" }),
            ),
        ] {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = linked::control_icon(icon, &name);
        }
    }
    if let Some(page) = catcher_page {
        for (slot, mob) in mob_catcher::menu_mobs(&bag, page).iter().enumerate() {
            stacks[slot] = mob.menu_icon();
            controls.push(Control {
                slot: slot as u8,
                tag: mob_catcher::RELEASE + slot as u64,
            });
        }
    }
    let title = if catcher_page.is_some() {
        "Captured mobs".to_owned()
    } else if let Some((_, settings, (filters::Kind::Alchemy, advanced, _))) = &filter {
        format!(
            "{}Alchemy - potion filters ({}/{})",
            if *advanced { "Advanced " } else { "" },
            alchemy::page_start(page) / alchemy::PAGE_SLOTS + 1,
            settings.templates.len().div_ceil(alchemy::PAGE_SLOTS)
        )
    } else if void_fluid_slot(page).is_some() {
        format!(
            "Void fluid filters: {}",
            if filter.as_ref().is_some_and(|(_, f, _)| f.allow) {
                "Allow"
            } else {
                "Block"
            }
        )
    } else if let Some((raw, settings, _)) = &filter {
        format!(
            "{}: {} / {:?}",
            item_id(raw)
                .unwrap_or_default()
                .trim_start_matches(NS)
                .replace('_', " "),
            if settings.storage {
                "Storage"
            } else if settings.allow {
                "Allow"
            } else {
                "Block"
            },
            settings.primary
        )
    } else if choice_page {
        format!(
            "Choose {} recipe",
            if page == processing::CRAFT_CHOICES {
                "crafting"
            } else {
                "stonecutting"
            }
        )
    } else if let Some(kind) = cooking_kind {
        let (_, title, _) = processing::cooking_tab(kind);
        let auto = smelting_state
            .as_ref()
            .is_some_and(|(_, state)| state.automatic.is_some());
        if auto {
            format!("{prefix}Auto {title} - input/fuel filters")
        } else {
            format!("{prefix}{title} - input | fuel | output")
        }
    } else if smith_slot.is_some() {
        format!("{prefix}Smithing - template | base | addition | result")
    } else if stone_slot.is_some() {
        format!("{prefix}Stonecutter - input | select | take result")
    } else if craft_slot.is_some() {
        format!("{prefix}Crafting - take result to backpack")
    } else if anvil_slot.is_some() {
        // The menu title is sent on open. Cost and validity change with the
        // real inputs and are refreshed in the level control (slot 6).
        format!("{prefix}Anvil")
    } else if let Some(screen) = &template_screen {
        screen.title()
    } else if ctx.display_page() {
        let display = &bag.settings.display;
        format!(
            "Display | slot {} | {} degrees | depth {} | color {}",
            display
                .slot
                .map_or_else(|| "-".into(), |s| (s + 1).to_string()),
            display.rotation,
            display.depth,
            display.color
        )
    } else if let Some((memory, storage_page)) = ctx.settings_page() {
        format!(
            "{} settings ({})",
            if memory { "Memory" } else { "No-sort" },
            storage_page + 1
        )
    } else if selector {
        format!(
            "Choose nested backpack ({}/{})",
            storage_page + 1,
            bag.items.len().div_ceil(PAGE_SIZE)
        )
    } else if let Some((_, advanced)) = &pump_state {
        format!("{prefix}{}Pump", if *advanced { "Advanced " } else { "" })
    } else if xp_slot.is_some() {
        format!("{prefix}XP Pump")
    } else if let Some(state) = &battery_state {
        access = battery::access();
        stacks = battery::screen(state, battery::capacity(&bag));
        format!("{prefix}Battery - charge | discharge")
    } else if let Some(state) = &tank_state {
        access = tank::access();
        stacks = tank::screen(state, tank::capacity(&bag, &bag.upgrades));
        format!("{prefix}Tank - drain | fill | results")
    } else if jukebox_index.is_some() {
        format!("{prefix}{} - Jukebox", TIERS[usize::from(tier)].1)
    } else if page == processing::PAGE {
        format!("{} - Processing", TIERS[usize::from(tier)].1)
    } else if page == UPGRADES {
        format!("{prefix}{} - Upgrades", TIERS[usize::from(tier)].1)
    } else {
        format!(
            "{prefix}{} ({}/{})",
            TIERS[usize::from(tier)].1,
            page + 1,
            bag.items.len().div_ceil(PAGE_SIZE)
        )
    };
    // Reopening the menu returns the held stack to the first empty inventory
    // slot. Update a fixed-layout filter in place so it stays on the cursor.
    if let OpenRequest::From {
        context: previous,
        destination: Destination::RefreshFilter(_),
    } = request
        && let Some((raw, _, _)) = &filter
    {
        let current = Context {
            menu: previous.menu,
            ..ctx
        };
        if current != previous {
            return false;
        }
        drop(store_lock);
        return host.menus.mutate_wide(
            world,
            kind,
            previous.menu,
            &access,
            &stacks,
            &[0; SLOTS],
            || {
                let Ok(mut views) = ACTIVE.lock() else {
                    return false;
                };
                let Some(view) = views.get_mut(&root_id).filter(|v| v.context == previous) else {
                    return false;
                };
                view.selector = Some(vec![Some(raw.to_vec())]);
                view.projection.clone_from(&stacks);
                view.bag = Some(bag.clone());
                true
            },
        );
    }
    let mut next = ActiveView {
        context: ctx,
        pending_upgrade_redraw: false,
        screen: None,
        processing_slots: (page == processing::PAGE || choice_page).then(|| contents.to_vec()),
        choices: choices
            .or(stone_choices)
            .or_else(|| craft_preview.map(|preview| vec![preview]))
            .or_else(|| smith_preview.map(|preview| vec![preview])),
        anvil_preview,
        projection: stacks.clone(),
        templates: template_screen.clone(),
        // The visible controls stand in for saved upgrades or nested bags.
        selector: if let Some((raw, _, _)) = &filter {
            Some(vec![Some(raw.to_vec())])
        } else if let Some(slot) = xp_slot.or(pump_slot) {
            Some(vec![bag.upgrades[slot].clone()])
        } else if let Some(slot) = anvil_slot.or(craft_slot).or(stone_slot).or(smith_slot) {
            Some(vec![bag.upgrades[slot].clone()])
        } else {
            selector.then(|| {
                contents
                    .iter()
                    .zip(&stacks)
                    .map(|(raw, marker)| marker.as_ref().and(raw.as_ref()).cloned())
                    .collect()
            })
        },
        bag: Some(bag.clone()),
    };
    // Updating live cargo must not reopen the visitor or return their cursor.
    if let OpenRequest::From {
        context: previous,
        destination: Destination::RefreshCargo(_),
    } = request
    {
        next.context.menu = previous.menu;
        if next.context != previous || page >= UPGRADES || ctx.infinity != 0 {
            return false;
        }
        let Some(&key) = KEY.get() else { return false };
        let Some(expected) = host.saved.read(&world, key) else {
            return false;
        };
        drop(store_lock);
        return host.menus.mutate_wide(
            world,
            kind,
            previous.menu,
            &access,
            &stacks,
            &[0; SLOTS],
            || {
                let Ok(_lock) = STORE_LOCK.try_lock() else {
                    return false;
                };
                if host.saved.read(&world, key).as_deref() != Some(expected.as_slice())
                    || !store.live_context(world, previous)
                {
                    return false;
                }
                let Ok(mut views) = ACTIVE.lock() else {
                    return false;
                };
                let Some(view) = views.get_mut(&root_id).filter(|v| v.context == previous) else {
                    return false;
                };
                next.screen = view.screen;
                *view = next;
                true
            },
        );
    }
    // Preserve real items on the cursor during fixed-layout updates, including
    // a child Pump's borrowed sample. Owner tank exchanges still reopen.
    if let OpenRequest::From {
        context: previous, ..
    } = request
        && previous.page == page
        && let Some(index) = processing::recipe_index(page)
            .or_else(|| previous.parent.and_then(|_| pump::index(page)))
            .or_else(|| previous.guest_holder.and_then(|_| tank::index(page)))
            .or_else(|| {
                // A paid filter sample stays on the visitor's cursor when a
                // placed child's automatic station refreshes its ghost slots.
                if previous.guest_holder.is_none()
                    && !(previous.placed.is_some() && previous.parent.is_some())
                {
                    return None;
                }
                let (index, station) = smelting_state.as_ref()?;
                station.automatic.as_ref().map(|_| *index)
            })
    {
        next.context.menu = previous.menu;
        if next.context != previous {
            return false;
        }
        drop(store_lock);
        return host
            .menus
            .mutate(world, kind, previous.menu, &access, &stacks, || {
                let Ok(_lock) = STORE_LOCK.lock() else {
                    return false;
                };
                if with_cached_store(world, |live| {
                    live.live_context(world, previous)
                        && live
                            .bags
                            .get(&live.canonical(bag_id))
                            .and_then(|bag| bag.upgrades.get(index))
                            .is_some_and(|raw| same_stack(raw, &bag.upgrades[index]))
                }) != Some(true)
                {
                    return false;
                }
                let Ok(mut views) = ACTIVE.lock() else {
                    return false;
                };
                let Some(view) = views.get_mut(&root_id).filter(|v| v.context == previous) else {
                    return false;
                };
                next.screen = view.screen;
                *view = next;
                true
            });
    }
    if let Ok(mut active) = ACTIVE.lock() {
        active.insert(root_id, next);
    } else {
        return false;
    }
    drop(store_lock);
    let storage_view = page < UPGRADES || page == processing::PAGE;
    let mut limits = vec![0; SLOTS];
    let mut policies = vec![Infinity::Finite; SLOTS];
    if page == UPGRADES {
        limits[..ctx.slots].fill(1);
        if !ctx.admin {
            for (slot, raw) in contents.iter().enumerate() {
                if raw.as_deref().is_some_and(admin_infinity) {
                    access[slot] = Access {
                        take: false,
                        insert: false,
                    };
                }
            }
        }
    } else if storage_view && ctx.infinity != 0 {
        for (slot, raw) in contents.iter().enumerate() {
            if raw.as_deref().is_none_or(processing::safe_stack) {
                policies[slot] = if ctx.infinity == 2 {
                    Infinity::Admin
                } else {
                    Infinity::Survival
                };
            }
        }
    }
    let managed = ManagedSlots {
        world,
        access: &access,
        controls: &controls,
        context: &context,
    };
    let cursor_controls = controls.iter().fold(0, |mask, control| {
        let tag = control.tag;
        let bit = 1 << control.slot;
        if (filter.is_some() && ((GHOST..FILTER_MODE).contains(&tag) || tag == FILTER_TAG_ADD))
            || pump_state
                .as_ref()
                .is_some_and(|(pump, _)| pump.cursor_mask() & bit != 0)
            || (tank_slot.is_some() && control.slot == 13)
            || (smelting_state
                .as_ref()
                .is_some_and(|(_, state)| state.automatic.is_some())
                && ((processing::COOK_INPUT_GHOST..processing::COOK_FUEL_GHOST + 20)
                    .contains(&tag)
                    || tag == 531))
        {
            mask | bit
        } else {
            mask
        }
    });
    let mut screen_slots =
        backpack_screen_slots(page, &access, &controls, &stacks, cursor_controls);
    let result = if battery_slot.is_some() {
        limits[..ctx.slots].fill(1);
        host.menus
            .open_limited(&player, kind, ctx.menu, &title, managed, &limits, || {
                Some(stacks)
            })
    } else if catcher_page.is_some()
        || tank_slot.is_some()
        || xp_slot.is_some()
        || pump_slot.is_some()
        || anvil_slot.is_some()
        || craft_slot.is_some()
        || stone_slot.is_some()
        || smith_slot.is_some()
        || smelting_page
    {
        host.menus
            .open(&player, kind, ctx.menu, &title, managed, || Some(stacks))
    } else if storage_view && ctx.infinity != 0 {
        host.menus.open_infinite(
            &player,
            kind,
            ctx.menu,
            &title,
            managed,
            &limits,
            &policies,
            || Some(stacks),
        )
    } else if storage_view && link.is_none() && processing::native_cooking_view(&bag) {
        host.menus
            .open_limited(&player, kind, ctx.menu, &title, managed, &limits, || {
                Some(stacks)
            })
    } else if jukebox_index.is_some() {
        let mut limits = [0; SLOTS];
        for slot in jukebox::menu_slots(ctx.slots) {
            limits[slot] = 1;
        }
        host.menus
            .open_limited(&player, kind, ctx.menu, &title, managed, &limits, || {
                Some(stacks)
            })
    } else {
        let mut limits = [0; SLOTS];
        if page == UPGRADES {
            limits[..ctx.slots].fill(1);
        }
        host.menus.open_conversion(
            &player,
            kind,
            ctx.menu,
            &title,
            managed,
            &limits,
            stack_effects::capacity,
            stack_effects::convert_click,
            || Some(stacks),
        )
    };
    if result {
        // A paid result may append to the carried stack. Its presentation
        // grants this only after the exact native result mask was accepted.
        let result_mask = controls
            .iter()
            .filter(|c| {
                matches!(
                    c.tag,
                    processing::CRAFT_TAKE
                        | processing::STONE_TAKE
                        | processing::SMITH_TAKE
                        | processing::ANVIL_TAKE
                )
            })
            .fold(0u64, |mask, c| mask | (1u64 << c.slot));
        if result_mask != 0
            && inventory_menu::require_result_actions()
                .is_ok_and(|actions| actions.allow(&player, kind, ctx.menu, result_mask))
        {
            for slot in &mut screen_slots {
                if result_mask & (1u64 << slot.index) != 0 {
                    slot.role = moddedmc_api::native_screen::Role::CursorControl;
                }
            }
        }
        let status = smelting_state
            .as_ref()
            .map(|(_, state)| state.screen_status());
        let no_sort_editor =
            ctx.settings_page().is_some_and(|(memory, _)| !memory) && !ctx.display_page();
        // Plain clients already use physical slot buttons. Do not install a
        // phantom Companion layout on a legacy Host, which would disable
        // that Host's otherwise available read-only gesture route.
        let screen = (!no_sort_editor || host.screens.available(&player))
            .then(|| {
                host.screens.show_view(
                    &player,
                    kind,
                    ctx.menu,
                    moddedmc_api::native_screen::Layout {
                        width: 176,
                        height: 225,
                        inventory: [8, 143, 201],
                        slots: &screen_slots,
                    },
                    moddedmc_api::native_screen::State {
                        text: status.as_deref().unwrap_or_default(),
                        progress: battery_state.as_ref().map(|state| {
                            let capacity = u64::from(battery::capacity(&bag)).max(1);
                            (u64::from(state.stored) * 100 / capacity).min(100) as u8
                        }),
                        ..Default::default()
                    },
                )
            })
            .flatten();
        if no_sort_editor {
            let samples = controls
                .iter()
                .filter(|control| {
                    control.tag == NOSORT_COLOR
                        || (NOSORT_TOGGLE..NOSORT_TOGGLE + PAGE_SIZE as u64).contains(&control.tag)
                })
                .fold(0u64, |mask, control| mask | (1u64 << control.slot));
            let gestures = inventory_menu::require_managed_catalogue()
                .is_ok_and(|gesture| gesture.allow(&player, kind, ctx.menu, samples, 0, false));
            moddedmc_api::native_screen::projected_slot_style(
                &player,
                kind,
                ctx.menu,
                samples,
                if gestures { samples } else { 0 },
            );
        } else if let Some(template) = &template_screen
            && let Some(samples) = template.preview_mask()
        {
            moddedmc_api::native_screen::projected_slot_style(&player, kind, ctx.menu, samples, 0);
        }
        if page < UPGRADES && ctx.slots > 0 {
            let initial = if ctx.guest_holder.is_none() {
                bag.settings
                    .search
                    .initial_phrase(|| templates::remember_for(world, ctx.owner.uuid))
            } else {
                ""
            };
            moddedmc_api::native_screen::physical_search_input::<BackpackSearch>(
                &player,
                kind,
                ctx.menu,
                (1u64 << ctx.slots) - 1,
                sophisticated_template_data::SearchSettings::MAX_UNITS,
                initial,
            );
        }
        if let (Some(screen), Some(anvil)) = (screen, &anvil_state) {
            moddedmc_api::native_screen::text_input(
                &player,
                screen,
                anvil.name.as_deref().unwrap_or_default(),
                workshop_text_from_screen,
            );
        }
        if let Some(view) = screen
            && template_screen
                .as_ref()
                .is_some_and(templates::Screen::allows_name)
        {
            moddedmc_api::native_screen::text_input(&player, view, "", workshop_text_from_screen);
        }
        if let Ok(mut active) = ACTIVE.lock()
            && let Some(view) = active.get_mut(&root_id).filter(|view| view.context == ctx)
        {
            view.screen = screen;
        }
    }
    if result && compacted && storage_view && link.is_none() && !bag.pending_compact.is_empty() {
        queue(
            world,
            owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(page),
            },
        );
    }
    if !result
        && let Ok(mut active) = ACTIVE.lock()
        && active.get(&root_id).is_some_and(|view| view.context == ctx)
    {
        active.remove(&root_id);
    }
    result
}
