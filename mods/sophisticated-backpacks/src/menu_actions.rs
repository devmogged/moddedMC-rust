//! Backpack menu actions and settings edits.
use super::*;

pub(super) fn action(event: Action<'_>) {
    let ctx = ACTIVE.lock().ok().and_then(|active| {
        active
            .values()
            .find(|view| view.context.menu == event.inventory)
            .filter(|view| !view.pending_upgrade_redraw)
            .map(|view| view.context)
    });
    let Some(ctx) = ctx else {
        return;
    };
    let Some(host) = HOST.get() else {
        return;
    };
    // Schedule next screen on the tick, after the existing menu's action callback has returned.
    let valid = host
        .entities
        .with_entity(event.world, ctx.owner.entity, |e| {
            ctx.owner.matches(e)
                && e.as_player()
                    .is_some_and(|p| p.name() == event.player.name())
                && authorized_context(event.world, e, ctx)
                && ctx.guest_holder.is_none_or(|holder| {
                    !(guest_filter_edit(ctx, event.tag)
                        || guest_cooking_edit(ctx, event.tag)
                        || guest_settings_edit(ctx, event.tag))
                        || guest_write_allowed(event.world, e, ctx, holder)
                })
        })
        .unwrap_or(false);
    if !valid {
        return;
    }
    if tank::index(ctx.page).is_some()
        && event.tag == tank::EXCHANGE
        && (ctx.guest_holder.is_none() || guest_tank_exchange(ctx, event.tag))
    {
        let Some(&kind) = KIND.get() else { return };
        let Some(cursor) = host.cursor.get(&event.player, kind, ctx.menu) else {
            return;
        };
        if !cursor.is_empty() {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::TankCursor {
                    context: ctx,
                    cursor,
                },
            );
        }
        return;
    }
    if let Some(holder) = ctx.guest_holder {
        if let Some(slot) = xp::index(ctx.page)
            && guest_resources(ctx)
            && xp::manual_action(event.tag)
        {
            if host
                .entities
                .with_entity(event.world, ctx.owner.entity, |viewer| {
                    ctx.owner.matches(viewer)
                        && guest_write_allowed(event.world, viewer, ctx, holder)
                })
                == Some(true)
            {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::XpExchange {
                        context: ctx,
                        slot,
                        tag: event.tag,
                    },
                );
            }
        } else if let Some(kind) = processing::cooking_page_kind(ctx.page)
            && guest_cooking_edit(ctx, event.tag)
        {
            edit_auto_cooking(&event, ctx, kind);
        } else if let Some(slot) = ctx.filter_slot()
            && guest_filter_edit(ctx, event.tag)
        {
            edit_filter(&event, ctx, slot);
        } else if let Some((memory, page)) = ctx.settings_page()
            && guest_settings_edit(ctx, event.tag)
        {
            edit_settings(&event, ctx, memory, page, None);
        } else if let Some(destination) = guest_navigation(ctx, event.tag, event.quick_move) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination,
                },
            );
        }
        return;
    }
    if event.tag == WORN_SHARING
        && ctx.settings_page().is_some()
        && !ctx.display_page()
        && ctx.parent.is_none()
        && ctx.placed.is_none()
        && storage_config::allows_opening_other_player_backpacks()
    {
        if let Ok(_guard) = STORE_LOCK.try_lock()
            && let Some(mut store) = read(event.world)
            && store.valid_context(ctx)
            && let Some(bag) = store
                .bags
                .get_mut(&ctx.link.map_or(ctx.bag, |link| link.canonical))
        {
            bag.settings.another_player_can_open = !bag.settings.another_player_can_open;
            if write(event.world, &store) {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(ctx.page),
                    },
                );
            }
        }
        return;
    }
    if let Some(page) = mob_catcher::menu_page(ctx.page) {
        let request = if (mob_catcher::RELEASE..mob_catcher::RELEASE + PAGE_SIZE as u64)
            .contains(&event.tag)
        {
            let uuid = ACTIVE.lock().ok().and_then(|views| {
                let view = views
                    .get(&ctx.root().0)
                    .filter(|view| view.context == ctx)?;
                let mobs = mob_catcher::menu_mobs(view.bag.as_ref()?, page);
                Some(
                    mobs.get((event.tag - mob_catcher::RELEASE) as usize)?
                        .identity(),
                )
            });
            let Some(uuid) = uuid else { return };
            OpenRequest::ReleaseMob { context: ctx, uuid }
        } else if let Ok(next) = u8::try_from(event.tag)
            && (next == UPGRADES
                || (mob_catcher::menu_page(next).is_some() && next.abs_diff(ctx.page) == 1))
        {
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(next),
            }
        } else {
            return;
        };
        queue(event.world, ctx.owner, request);
        return;
    }
    if ctx.page == UPGRADES
        && ctx.link.is_none()
        && (tool_swapper::TOGGLE..tool_swapper::TOGGLE + u64::from(MAX_UPGRADES))
            .contains(&event.tag)
    {
        tool_swapper::toggle_from_menu(&event, ctx, (event.tag - tool_swapper::TOGGLE) as usize);
        return;
    }
    if ctx.page == UPGRADES && event.tag == sleeping::TOGGLE {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::ToggleBed { context: ctx },
        );
        return;
    }
    if ctx.page == UPGRADES && event.tag == u64::from(mob_catcher::MENU) {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(mob_catcher::MENU),
            },
        );
        return;
    }
    if ctx.page == UPGRADES
        && ctx.parent.is_none()
        && (ctx.link.is_none() || ctx.guest_holder.is_none())
        && matches!(event.tag, inception::ORDER | inception::TOGGLE)
    {
        inception::toggle(&event, ctx);
        return;
    }
    if let Some(slot) = pump::index(ctx.page) {
        if event.tag == u64::from(UPGRADES) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(UPGRADES),
                },
            );
            return;
        }
        let cursor = if pump::Pump::is_filter(event.tag) {
            let Some(&kind) = KIND.get() else { return };
            let Some(cursor) = host.cursor.get(&event.player, kind, ctx.menu) else {
                return;
            };
            Some(cursor)
        } else {
            None
        };
        let Ok(_lock) = STORE_LOCK.lock() else { return };
        let Some(expected) = displayed_child(ctx, 0) else {
            return;
        };
        let Some(mut store) = read(event.world) else {
            return;
        };
        if !store.live_context(event.world, ctx) {
            return;
        }
        let Some(raw) = store.recipe_upgrade_mut(ctx, slot) else {
            return;
        };
        if !same_stack(&Some(raw.clone()), &expected) {
            return;
        }
        let bytes = raw.as_slice();
        let Some(mut pump) = pump::Pump::decode(bytes) else {
            return;
        };
        if !pump.edit(bytes, event.tag, cursor.as_deref()) {
            return;
        }
        let Some(next) = pump.encode(bytes) else {
            return;
        };
        *raw = next;
        if write(event.world, &store) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(slot) = xp::index(ctx.page) {
        if event.tag == u64::from(UPGRADES) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(UPGRADES),
                },
            );
        } else if xp::manual_action(event.tag) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::XpExchange {
                    context: ctx,
                    slot,
                    tag: event.tag,
                },
            );
        } else {
            let Ok(_lock) = STORE_LOCK.lock() else {
                return;
            };
            let Some(expected) = displayed_child(ctx, 0) else {
                return;
            };
            let Some(mut store) = read(event.world) else {
                return;
            };
            if !store.live_context(event.world, ctx) {
                return;
            }
            let Some(raw) = store.recipe_upgrade_mut(ctx, slot) else {
                return;
            };
            if !same_stack(&Some(raw.clone()), &expected) {
                return;
            }
            let bytes = raw.as_slice();
            let Some(mut pump) = xp::Pump::decode(bytes) else {
                return;
            };
            if !pump.edit(event.tag) {
                return;
            }
            let Some(next) = pump.encode(bytes) else {
                return;
            };
            *raw = next;
            if write(event.world, &store) {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(ctx.page),
                    },
                );
            }
        }
        return;
    }
    if ctx.page == templates::PAGE {
        templates::action(&event, ctx);
        return;
    }
    if let Some((memory, page)) = ctx.settings_page() {
        if !ctx.display_page() && event.tag == templates::OPEN {
            templates::navigate(event.world, ctx, templates::View::List(0));
        } else if !ctx.display_page() && event.tag == u64::from(DISPLAY_PAGE + page) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(DISPLAY_PAGE + page),
                },
            );
        } else if event.tag == u64::from(page) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(page),
                },
            );
        } else {
            edit_settings(&event, ctx, memory, page, None);
        }
        return;
    }
    if ctx.page < UPGRADES && event.tag == SORT_COUNT {
        edit_settings(&event, ctx, false, ctx.page, None);
        return;
    }
    if let Some(slot) = ctx.filter_slot() {
        if event.tag == u64::from(UPGRADES) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(UPGRADES),
                },
            );
        } else if event.tag == VOID_FLUID_TOGGLE {
            let page = if void_fluid_slot(ctx.page).is_some() {
                FILTER_PAGE
            } else {
                VOID_FLUID_PAGE
            };
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(page + slot as u8),
                },
            );
        } else if matches!(event.tag, alchemy::PREVIOUS | alchemy::NEXT) {
            if let Some(page) = alchemy::turn_page(ctx.page, slot, event.tag) {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(page),
                    },
                );
            }
        } else {
            edit_filter(&event, ctx, slot);
        }
        return;
    }
    if let Some(kind) = processing::cooking_page_kind(ctx.page)
        && auto_cooking_control(event.tag)
    {
        edit_auto_cooking(&event, ctx, kind);
        return;
    }
    let destination = if processing::is_choice_page(ctx.page) {
        if event.tag == u64::from(processing::PAGE) {
            Destination::Page(processing::PAGE)
        } else if let Some(index) = event
            .tag
            .checked_sub(processing::CHOICE_TAG)
            .and_then(|i| usize::try_from(i).ok())
        {
            Destination::RecipeChoice(index)
        } else {
            return;
        }
    } else if event.tag == processing::RECIPE_SHIFT && processing::recipe_index(ctx.page).is_some()
    {
        Destination::RecipeShift
    } else if let Some(destination) = workstation_navigation(ctx, event.tag, event.quick_move) {
        destination
    } else if workstation_page(ctx.page) {
        return;
    } else if let Some(page) = ctx.selector_page() {
        if event.tag == u64::from(page) {
            Destination::Page(page)
        } else if let Some(slot) = event
            .tag
            .checked_sub(OPEN_CHILD)
            .and_then(|slot| usize::try_from(slot).ok())
            && slot < ctx.slots
        {
            Destination::Child(slot)
        } else {
            return;
        }
    } else if let Some(destination) = resource_navigation(ctx, event.tag) {
        destination
    } else if ctx.page == UPGRADES
        && (XP_OPEN..XP_OPEN + u64::from(MAX_UPGRADES)).contains(&event.tag)
    {
        Destination::Page(xp::FIRST_PAGE + (event.tag - XP_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (pump::OPEN..pump::OPEN + u64::from(MAX_UPGRADES)).contains(&event.tag)
    {
        Destination::Page(pump::FIRST_PAGE + (event.tag - pump::OPEN) as u8)
    } else if (ctx.page < UPGRADES
        && (event.tag == u64::from(MEMORY_PAGE + ctx.page)
            || event.tag == u64::from(NOSORT_PAGE + ctx.page)
            || event.tag == u64::from(DISPLAY_PAGE + ctx.page)))
        || (ctx.page == UPGRADES
            && ((u64::from(FILTER_PAGE)..u64::from(FILTER_PAGE + MAX_UPGRADES))
                .contains(&event.tag)
                || (u8::try_from(event.tag)
                    .ok()
                    .and_then(jukebox_slot)
                    .is_some())))
    {
        Destination::Page(event.tag as u8)
    } else if event.tag == RETURN_PARENT && ctx.parent.is_some() {
        Destination::Parent
    } else if ctx.parent.is_none() && ctx.page == 0 && event.tag == linked::LINK {
        Destination::Link
    } else if ctx.parent.is_none() && ctx.page == 0 && event.tag == linked::CLEAR {
        Destination::ClearLinker
    } else if ctx.parent.is_none()
        && ctx.page == 0
        && event.tag == linked::UNLINK
        && ctx.link.is_some()
    {
        Destination::Unlink
    } else if ctx.jukebox_slot().is_some()
        && let Some(control) = jukebox::Control::from_tag(event.tag)
    {
        Destination::Jukebox(control)
    } else if ctx.page == processing::PAGE
        && let Some(op) = processing::Operation::from_tag(event.tag)
    {
        Destination::Process(op)
    } else if ctx.page == 0 && ctx.parent.is_none() && event.tag == u64::from(processing::PAGE) {
        Destination::Page(processing::PAGE)
    } else if event.tag <= u64::from(UPGRADES)
        || (ctx.parent.is_none()
            && ctx.inception
            && ctx.page < UPGRADES
            && event.tag == u64::from(SELECTOR + ctx.page))
    {
        Destination::Page(event.tag as u8)
    } else {
        return;
    };
    queue(
        event.world,
        ctx.owner,
        OpenRequest::From {
            context: ctx,
            destination,
        },
    );
}

pub(super) fn no_sort_click(event: inventory_menu::GhostClick<'_>) {
    let click = || {
        if event.kind != inventory_menu::GhostClickKind::Pickup
            || event.player_slot.is_some()
            || event.cursor.is_some_and(|cursor| !cursor.is_empty())
        {
            return None;
        }
        let select = match event.button {
            0 => true,
            1 => false,
            _ => return None,
        };
        let ctx: Context = serde_json::from_slice(event.context).ok()?;
        let (memory, page) = ctx.settings_page()?;
        if ctx.menu != event.inventory || memory || ctx.display_page() || !active(ctx) {
            return None;
        }
        let slot = event.slot?;
        let tag = if slot == usize::from(NOSORT_COLOR_SLOT) && ctx.guest_holder.is_none() {
            NOSORT_COLOR
        } else if slot < ctx.slots {
            NOSORT_TOGGLE + slot as u64
        } else {
            return None;
        };
        let &kind = KIND.get()?;
        if !inventory_menu::require_cursor()
            .ok()?
            .get(&event.player, kind, event.inventory)?
            .is_empty()
        {
            return None;
        }
        let host = HOST.get()?;
        host.entities
            .with_entity(event.world, ctx.owner.entity, |e| {
                ctx.owner.matches(e)
                    && e.as_player()
                        .is_some_and(|p| p.name() == event.player.name())
                    && authorized_context(event.world, e, ctx)
            })?
            .then_some(())?;
        edit_settings(
            &Action::click(event.player, event.world, event.inventory, tag, false),
            ctx,
            false,
            page,
            Some(select),
        );
        Some(())
    };
    let _ = click();
}

fn edit_settings(event: &Action<'_>, ctx: Context, memory: bool, page: u8, select: Option<bool>) {
    let Some(host) = HOST.get() else {
        return;
    };
    let Ok(_guard) = STORE_LOCK.lock() else {
        return;
    };
    let Some(snapshot) = ACTIVE.lock().ok().and_then(|active| {
        let view = active.get(&ctx.root().0)?;
        (view.context == ctx).then(|| view.bag.clone()).flatten()
    }) else {
        return;
    };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !placed_transfer::live_session(event.world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return;
    }
    let canonical = store.canonical(ctx.bag);
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return;
    };
    if bag.settings != snapshot.settings
        || bag.items.len() != snapshot.items.len()
        || !bag
            .items
            .iter()
            .zip(&snapshot.items)
            .all(|(a, b)| same_stack(a, b))
    {
        return;
    }
    match event.tag {
        tag if ctx.display_page()
            && (DISPLAY_SLOT..DISPLAY_SLOT + PAGE_SIZE as u64).contains(&tag) =>
        {
            let index = usize::from(page) * PAGE_SIZE + (tag - DISPLAY_SLOT) as usize;
            if index >= bag.items.len() {
                return;
            }
            bag.settings.display.toggle(index);
        }
        DISPLAY_ROTATE_LEFT if ctx.display_page() => bag.settings.display.rotate(false),
        DISPLAY_ROTATE_RIGHT if ctx.display_page() => bag.settings.display.rotate(true),
        DISPLAY_DEPTH_DOWN if ctx.display_page() => bag.settings.display.offset(-1),
        DISPLAY_DEPTH_UP if ctx.display_page() => bag.settings.display.offset(1),
        DISPLAY_DEPTH_RESET if ctx.display_page() => bag.settings.display.depth = 0,
        DISPLAY_COLOR if ctx.display_page() => {
            bag.settings.display.color = (bag.settings.display.color % 16 + 1) % 16
        }
        SORT_COUNT if ctx.page < UPGRADES => {
            // Infinite inventory slots cannot be cleared or overwritten.
            if bag.infinity() != 0 {
                return;
            }
            let mut settings = bag.settings.clone();
            settings
                .no_sort
                .extend((0..bag.items.len()).filter(|&i| mob_catcher::blocked(bag, i)));
            let base = stack_effects::base_limit(&bag.upgrades);
            let Some(sorted) = settings.sort(
                &bag.items,
                &host.stacks,
                |raw| {
                    let id = item_id(raw)?;
                    let native = host.stacks.info(raw)?.max_count;
                    Some(stack_effects::limit(&id, native, base))
                },
                |id| host.tags.memberships("item", id),
            ) else {
                event.player.action_bar(
                    "Cannot sort without changing reserved slots or exceeding capacity.",
                );
                return;
            };
            bag.items = sorted;
        }
        NOSORT_COLOR
            if !memory
                && !ctx.display_page()
                && ctx.guest_holder.is_none()
                && ctx.settings_page().is_some() =>
        {
            bag.settings.no_sort_color = bag.settings.no_sort_color.cycle(select == Some(false));
        }
        SORT_MODE if !memory && ctx.settings_page().is_some() => {
            bag.settings.sort_mode = bag.settings.sort_mode.next();
        }
        SETTINGS_SELECT_ALL | SETTINGS_CLEAR_ALL if !ctx.display_page() => {
            let select = event.tag == SETTINGS_SELECT_ALL;
            if !bag.settings.select_all(memory, select, &bag.items) {
                return;
            }
        }
        MEMORY_COMPONENTS if memory => {
            bag.settings.ignore_components = !bag.settings.ignore_components;
            if !bag.settings.ignore_components {
                for (&index, template) in &mut bag.settings.memory {
                    if let Some(raw) = bag
                        .items
                        .get(index)
                        .and_then(|s| s.as_deref())
                        .and_then(filters::ghost)
                    {
                        *template = raw;
                    }
                }
            }
        }
        tag if memory && (MEMORY_TOGGLE..MEMORY_TOGGLE + PAGE_SIZE as u64).contains(&tag) => {
            let index = usize::from(page) * PAGE_SIZE + (tag - MEMORY_TOGGLE) as usize;
            let Some(raw) = bag.items.get(index) else {
                return;
            };
            if !bag.settings.select(index, raw.as_deref()) {
                return;
            }
            event
                .player
                .action_bar(if bag.settings.memory.contains_key(&index) {
                    "Memory slot selected"
                } else {
                    "Memory slot cleared"
                });
        }
        tag if !memory && (NOSORT_TOGGLE..NOSORT_TOGGLE + PAGE_SIZE as u64).contains(&tag) => {
            let index = usize::from(page) * PAGE_SIZE + (tag - NOSORT_TOGGLE) as usize;
            if index >= bag.items.len() {
                return;
            }
            if let Some(select) = select {
                let changed = if select {
                    bag.settings.no_sort.insert(index)
                } else {
                    bag.settings.no_sort.remove(&index)
                };
                if !changed {
                    return;
                }
            } else {
                bag.settings.toggle_no_sort(index);
            }
            event
                .player
                .action_bar(if bag.settings.no_sort.contains(&index) {
                    "Slot excluded from sorting"
                } else {
                    "Slot included in sorting"
                });
        }
        _ => return,
    }
    if write(event.world, &store) {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(ctx.page),
            },
        );
    }
}

fn edit_auto_cooking(event: &Action<'_>, ctx: Context, kind: crafting::CookingKind) {
    use processing::{COOK_FUEL_GHOST, COOK_INPUT_GHOST};
    let (Some(host), Some(&menu_kind)) = (HOST.get(), KIND.get()) else {
        return;
    };
    let cursor = if ctx.parent.is_some()
        || (COOK_INPUT_GHOST..COOK_FUEL_GHOST + 20).contains(&event.tag)
        || event.tag == 531
    {
        let Some(cursor) = host.cursor.get(&event.player, menu_kind, ctx.menu) else {
            return;
        };
        cursor
    } else {
        Vec::new()
    };
    if ctx.parent.is_some() && guest_resource_carrier(ctx, &cursor) {
        return;
    }
    let Ok(_lock) = STORE_LOCK.lock() else { return };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !active(ctx)
        || !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !placed_transfer::live_session(event.world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return;
    }
    let Some(bag) = store.recipe_bag_mut(ctx) else {
        return;
    };
    let Some((index, mut state)) = processing::Smelting::on_page(bag, ctx.page) else {
        return;
    };
    // Only edit the installed station shown in this guest's live menu. Passive
    // work refreshes the view's bag snapshot alongside the physical station.
    if (ctx.guest_holder.is_some() || ctx.parent.is_some())
        && !displayed_cooking_wrapper(ctx, index, &bag.upgrades[index])
    {
        return;
    }
    let Some(auto) = state.automatic.as_mut() else {
        return;
    };
    let Ok(craft) = crafting::require() else {
        return;
    };
    use filters::Primary;
    match event.tag {
        tag if (COOK_INPUT_GHOST..COOK_INPUT_GHOST + 20).contains(&tag) => {
            if !cursor.is_empty() && craft.cooking_recipe(event.world, kind, &cursor).is_none() {
                return;
            }
            if !auto.input.set_template(
                (tag - COOK_INPUT_GHOST) as usize,
                (!cursor.is_empty()).then_some(cursor.as_slice()),
            ) {
                return;
            }
        }
        tag if (COOK_FUEL_GHOST..COOK_FUEL_GHOST + 20).contains(&tag) => {
            if !cursor.is_empty() && craft.cooking_fuel(kind, &cursor).is_none() {
                return;
            }
            if !auto.fuel.set_template(
                (tag - COOK_FUEL_GHOST) as usize,
                (!cursor.is_empty()).then_some(cursor.as_slice()),
            ) {
                return;
            }
        }
        527 => auto.input.allow = !auto.input.allow,
        528 => {
            auto.input.primary = match auto.input.primary {
                Primary::Item => Primary::Mod,
                Primary::Mod => Primary::Tags,
                Primary::Tags => Primary::Item,
            }
        }
        529 => auto.input.durability = !auto.input.durability,
        530 => auto.input.components = !auto.input.components,
        531 if auto.input.primary == Primary::Tags => {
            let Some(id) = item_id(&cursor) else { return };
            let Some(tags) = host.tags.memberships("item", &id) else {
                return;
            };
            let Some(tag) = tags.into_iter().find(|tag| !auto.input.tags.contains(tag)) else {
                return;
            };
            auto.input.tags.push(tag);
        }
        532 if auto.input.primary == Primary::Tags => {
            auto.input.tags.pop();
        }
        533 if auto.input.primary == Primary::Tags => auto.input.any_tag = !auto.input.any_tag,
        536 => auto.fuel.allow = !auto.fuel.allow,
        _ => return,
    }
    auto.reset_cooldowns();
    let Some(next) = bag.upgrades[index]
        .as_deref()
        .and_then(|raw| state.encode(raw))
    else {
        return;
    };
    bag.upgrades[index] = Some(next);
    if write(event.world, &store) {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(ctx.page),
            },
        );
    }
}

fn edit_filter(event: &Action<'_>, ctx: Context, slot: usize) {
    let (Some(host), Some(&kind)) = (HOST.get(), KIND.get()) else {
        return;
    };
    let cursor = if (GHOST..FILTER_MODE).contains(&event.tag) || event.tag == FILTER_TAG_ADD {
        let Some(cursor) = host.cursor.get(&event.player, kind, ctx.menu) else {
            return;
        };
        Some(cursor)
    } else {
        None
    };
    // This new registered ghost is scoped to the already authorized direct
    // owner and the real selected ordinary physical carrier, not worn cargo.
    // Do not obtain a new native player image while holding the archive lock.
    let selected_vesper = cursor
        .as_deref()
        .is_some_and(|raw| item_id(raw).as_deref() == Some(feeding::VESPER_STEW))
        && ctx.parent.is_none()
        && ctx.placed.is_none()
        && ctx.link.is_none()
        && ctx.guest_holder.is_none()
        && !ctx.admin
        && ctx.infinity == 0
        && host
            .entities
            .with_entity(event.world, ctx.owner.entity, |entity| {
                ctx.owner.matches(entity)
                    && entity.as_player().is_some()
                    && host.mobs.game_mode(entity) == Some(0)
                    && entity
                        .player_selected_slot()
                        .filter(|&slot| slot < 9)
                        .and_then(|slot| entity.player_inventory_stack(slot))
                        .as_deref()
                        .and_then(single_bag)
                        == Some(ctx.root())
            })
            == Some(true);
    let Ok(_guard) = STORE_LOCK.lock() else {
        return;
    };
    let Some(expected) = displayed_child(ctx, 0) else {
        return;
    };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !placed_transfer::live_session(event.world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return;
    }
    let canonical = store.canonical(ctx.bag);
    let ordinary_vesper = selected_vesper && alchemy::ordinary_vesper_root(&store, ctx.root());
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return;
    };
    let Some(raw) = bag.upgrades.get_mut(slot) else {
        return;
    };
    if !same_stack(raw, &expected) {
        return;
    }
    let Some(bytes) = raw.as_deref() else {
        return;
    };
    let Some(mut filter) = filters::Filter::read(bytes) else {
        return;
    };
    let Some((kind, advanced, _)) = filters::kind(bytes) else {
        return;
    };
    use filters::{Direction, Kind, Primary};
    match event.tag {
        tag if kind == Kind::Void
            && void_fluid_slot(ctx.page).is_some()
            && (GHOST..FILTER_MODE).contains(&tag) =>
        {
            if !cursor
                .as_deref()
                .is_some_and(|cursor| filter.set_void_fluid((tag - GHOST) as usize, cursor))
            {
                event.player.action_bar("Select a fluid container.");
                return;
            }
        }
        tag if kind == Kind::Alchemy => {
            let changed = if (GHOST..FILTER_MODE).contains(&tag) {
                cursor.as_deref().is_some_and(|cursor| {
                    alchemy::set_template(
                        &mut filter,
                        (tag - GHOST) as usize,
                        cursor,
                        ordinary_vesper && !advanced,
                        |one| {
                            moddedmc_api::stacks::require_inspection()
                                .ok()?
                                .potion_effects(one)
                        },
                    )
                })
            } else {
                alchemy::edit(&mut filter, tag, ctx.placed.is_some(), advanced)
            };
            if !changed {
                return;
            }
        }
        tag if (GHOST..FILTER_MODE).contains(&tag) => {
            if kind == Kind::Deposit && filter.storage {
                return;
            }
            let Some(cursor) = cursor else {
                return;
            };
            if kind == Kind::Compacting
                && !cursor.is_empty()
                && !processing::can_compact(
                    event.world,
                    &cursor,
                    advanced,
                    filter.compact_non_reversible,
                )
            {
                event
                    .player
                    .action_bar("This item has no eligible compacting recipe.");
                return;
            }
            if kind == Kind::Feeding
                && !cursor.is_empty()
                && !filters::ghost(&cursor).is_some_and(|one| {
                    moddedmc_api::stacks::require_inspection().is_ok_and(|inspect| {
                        inspect.food(&one).is_some_and(|food| food.nutrition >= 1)
                    })
                })
            {
                event.player.action_bar("Select an edible food item.");
                return;
            }
            let slot = (tag - GHOST) as usize;
            let template = (!cursor.is_empty()).then_some(cursor.as_slice());
            let native = moddedmc_api::stacks::require().ok();
            let changed = filter.set_upgrade_template(kind, slot, template, native.as_ref());
            if !changed {
                return;
            }
        }
        FILTER_ENABLED => filter.enabled = !filter.enabled,
        FILTER_MODE if kind != Kind::Refill => {
            if kind == Kind::Deposit {
                deposit::cycle_mode(&mut filter);
            } else if matches!(
                kind,
                Kind::Compacting | Kind::Void | Kind::Feeding | Kind::ToolSwapper
            ) {
                filter.allow = !filter.allow;
            } else if filter.storage {
                filter.storage = false;
                filter.allow = false;
            } else if filter.allow {
                filter.storage = true;
            } else {
                filter.allow = true;
            }
        }
        FILTER_DIRECTION if kind == Kind::Io => {
            filter.direction = match filter.direction {
                Direction::Both => Direction::Input,
                Direction::Input => Direction::Output,
                Direction::Output => Direction::Both,
            }
        }
        COMPACT_NON_REVERSIBLE if kind == Kind::Compacting => {
            filter.compact_non_reversible = !filter.compact_non_reversible;
            event.player.action_bar(if filter.compact_non_reversible {
                "Compact reversible and non-reversible recipes"
            } else {
                "Compact reversible recipes only"
            });
        }
        COMPACT_IN_GUI if kind == Kind::Compacting => {
            filter.compact_in_gui = !filter.compact_in_gui;
            event.player.action_bar(if filter.compact_in_gui {
                "Automatic compaction in storage screen enabled"
            } else {
                "Automatic compaction in storage screen disabled"
            });
        }
        VOID_MODE if kind == Kind::Void => {
            use filters::VoidMode;
            filter.void_mode = filter.void_mode.next(advanced);
            event.player.action_bar(match filter.void_mode {
                VoidMode::Always => "Void matching inserted items",
                VoidMode::SlotOverflow => "Void matching slot overflow",
                VoidMode::StorageOverflow => "Void matching storage overflow",
            });
        }
        VOID_IN_GUI if kind == Kind::Void => {
            filter.void_in_gui = !filter.void_in_gui;
            event.player.action_bar(if filter.void_in_gui {
                "Void matching changed storage slots"
            } else {
                "Do not void items placed in the storage screen"
            });
        }
        FEEDING_HUNGER if kind == Kind::Feeding && advanced => {
            use player_upgrades::HungerLevel;
            filter.feeding.level = match filter.feeding.level {
                HungerLevel::Any => HungerLevel::Half,
                HungerLevel::Half => HungerLevel::Full,
                HungerLevel::Full => HungerLevel::Any,
            };
            event.player.action_bar(match filter.feeding.level {
                HungerLevel::Any => "Feed whenever hungry",
                HungerLevel::Half => "Feed when half the food nutrition is missing",
                HungerLevel::Full => "Feed when the full food nutrition is missing",
            });
        }
        FEEDING_HURT if kind == Kind::Feeding && advanced => {
            filter.feeding.immediate_when_hurt = !filter.feeding.immediate_when_hurt;
            event
                .player
                .action_bar(if filter.feeding.immediate_when_hurt {
                    "Feed immediately when hurt and hungry"
                } else {
                    "Ignore health when feeding"
                });
        }
        MAGNET_ITEMS if kind == Kind::Magnet => {
            filter.magnet.items = !filter.magnet.items;
        }
        MAGNET_XP if kind == Kind::Magnet => {
            filter.magnet.xp = !filter.magnet.xp;
        }
        TOOL_SWAP_WEAPON if kind == Kind::ToolSwapper => {
            filter.tool_swapper.swap_weapon = !filter.tool_swapper.swap_weapon;
        }
        TOOL_SWAP_MODE if kind == Kind::ToolSwapper => {
            filter.tool_swapper.mode = filter.tool_swapper.mode.next();
        }
        FILTER_PRIMARY if advanced && kind != Kind::Refill => {
            filter.primary = match filter.primary {
                Primary::Item => Primary::Mod,
                Primary::Mod => Primary::Tags,
                Primary::Tags => Primary::Item,
            }
        }
        FILTER_DAMAGE if advanced && kind != Kind::Refill => filter.durability = !filter.durability,
        FILTER_COMPONENTS if advanced && kind != Kind::Refill => {
            filter.components = !filter.components
        }
        FILTER_TAG_ADD if advanced && kind != Kind::Refill && filter.primary == Primary::Tags => {
            let Some(id) = cursor.as_deref().and_then(item_id) else {
                return;
            };
            let Some(tags) = host.tags.memberships("item", &id) else {
                return;
            };
            let Some(tag) = tags.into_iter().find(|t| !filter.tags.contains(t)) else {
                event.player.action_bar("No additional tags on held item.");
                return;
            };
            event.player.action_bar(&format!("Added filter tag #{tag}"));
            filter.tags.push(tag);
        }
        FILTER_TAG_REMOVE
            if advanced && kind != Kind::Refill && filter.primary == Primary::Tags =>
        {
            let Some(tag) = filter.tags.pop() else {
                return;
            };
            event
                .player
                .action_bar(&format!("Removed filter tag #{tag}"));
        }
        FILTER_ANY_TAG if advanced && kind != Kind::Refill && filter.primary == Primary::Tags => {
            filter.any_tag = !filter.any_tag;
            event.player.action_bar(if filter.any_tag {
                "Match any selected tag"
            } else {
                "Match all selected tags"
            });
        }
        FILTER_BLOCK_PICK if advanced && kind == Kind::Refill => {
            filter.block_pick = !filter.block_pick
        }
        tag if advanced
            && kind == Kind::Refill
            && (FILTER_TARGET..FILTER_TARGET + filter.templates.len() as u64).contains(&tag) =>
        {
            let index = (tag - FILTER_TARGET) as usize;
            if !filter.templates.get(index).is_some_and(Option::is_some) {
                return;
            }
            filter.targets[index] = (filter.targets[index] + 1) % 12;
            event.player.action_bar(&format!(
                "Refill target: {}",
                match filter.targets[index] {
                    0 => "ANY".to_owned(),
                    1 => "Main hand".to_owned(),
                    2 => "Offhand".to_owned(),
                    n => format!("Hotbar {}", n - 2),
                }
            ));
        }
        _ => return,
    }
    let Some(replacement) = filter.write(bytes) else {
        return;
    };
    *raw = Some(replacement);
    if write(event.world, &store) {
        // Advanced refill adds or removes a target button with each template.
        let destination =
            if (GHOST..FILTER_MODE).contains(&event.tag) && !(kind == Kind::Refill && advanced) {
                Destination::RefreshFilter(ctx.page)
            } else {
                Destination::Page(ctx.page)
            };
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination,
            },
        );
    }
}
