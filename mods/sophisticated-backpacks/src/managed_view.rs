//! Managed backpack view admission, slot callbacks and projection.
use super::*;

pub(super) fn valid(event: Validity<'_>) -> bool {
    let Ok(context) = serde_json::from_slice::<Context>(event.context) else {
        return false;
    };
    if context.menu != event.inventory || !active(context) {
        return false;
    }
    if (context.page == UPGRADES || context.placed.is_some() || context.infinity == 2)
        && context.admin
            != HOST
                .get()
                .is_some_and(|h| h.menus.gamemaster(&event.player))
    {
        return false;
    }
    let ordinary_cooking = processing::cooking_page_kind(context.page).is_some()
        && processing::ordinary_registered_cooking_context(context);
    let (authorized, direct_main) = HOST
        .get()
        .and_then(|h| {
            h.entities
                .with_entity(event.world, context.owner.entity, |entity| {
                    let allowed = context.owner.matches(entity)
                        && entity
                            .as_player()
                            .is_some_and(|player| player.name() == event.player.name())
                        && authorized_context(event.world, entity, context);
                    let direct = allowed
                        && ordinary_cooking
                        && direct_main_carrier(entity, context.bag, context.tier);
                    (allowed, direct)
                })
        })
        .unwrap_or((false, false));
    if ordinary_cooking && !refresh_registered_cooking_main(context, direct_main) {
        return false;
    }
    authorized
}
pub(super) fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return false;
    };
    if !accepts_item(ctx, slot, stack) {
        return false;
    }
    if processing::smith_index(ctx.page).is_some() {
        return processing::Smithing::menu_accepts(slot, |role| {
            crafting::require().is_ok_and(|craft| craft.smithing_menu_ingredient(role, stack))
        });
    }
    if ctx.page == UPGRADES
        || ctx.jukebox_slot().is_some()
        || tank::index(ctx.page).is_some()
        || battery::index(ctx.page).is_some()
        || processing::anvil_index(ctx.page).is_some()
        || processing::craft_index(ctx.page).is_some()
        || processing::stone_index(ctx.page).is_some()
        || processing::cooking_page_kind(ctx.page).is_some()
    {
        return true;
    }
    let Some(host) = HOST.get() else {
        return false;
    };
    ACTIVE
        .lock()
        .ok()
        .and_then(|active| {
            let view = active.get(&ctx.root().0)?;
            if view.context != ctx {
                return None;
            }
            let bag = view.bag.as_ref()?;
            if ctx.inception && carrier(stack).is_some() && !inception::active(bag) {
                return Some(false);
            }
            Some(
                !mob_catcher::blocked(
                    bag,
                    usize::from(ctx.storage_page()) * PAGE_SIZE + usize::from(slot),
                ) && filters::manual_slot_allowed(
                    bag,
                    usize::from(ctx.storage_page()) * PAGE_SIZE + usize::from(slot),
                    stack,
                    &host.stacks,
                ),
            )
        })
        .unwrap_or(false)
}
pub(super) fn accepts_item(ctx: Context, slot: u8, stack: &[u8]) -> bool {
    if processing::smith_index(ctx.page).is_some() {
        return usize::from(slot) < processing::Smithing::ROLES.len()
            && processing::station_recipe_stack(stack);
    }
    if processing::stone_index(ctx.page).is_some() {
        return slot == 0 && processing::station_recipe_stack(stack);
    }
    if processing::craft_index(ctx.page).is_some() {
        return processing::GRID_SLOTS.contains(&usize::from(slot))
            && processing::grid_stack(stack);
    }
    if ctx.jukebox_slot().is_some() {
        return ctx.link.is_none()
            && jukebox::menu_slots(ctx.slots).any(|index| index == usize::from(slot))
            && jukebox::accepts_disc(stack);
    }
    if ctx.selector_page().is_some()
        || processing::is_choice_page(ctx.page)
        || xp::index(ctx.page).is_some()
        || pump::index(ctx.page).is_some()
        || ctx.filter_slot().is_some()
        || ctx.settings_page().is_some()
        || usize::from(slot) >= ctx.slots
    {
        return false;
    }
    if processing::cooking_page_kind(ctx.page).is_some() {
        slot < 2 && processing::cooking_menu_stack(ctx, slot, stack)
    } else if tank::index(ctx.page).is_some() {
        tank::accepts(usize::from(slot), stack)
    } else if processing::anvil_index(ctx.page).is_some() {
        processing::anvil_input(usize::from(slot), stack)
    } else if battery::index(ctx.page).is_some() {
        battery::accepts(stack)
    } else if ctx.page == UPGRADES {
        single_item_id(stack).is_some_and(|id| {
            upgrade(&id) && ((ctx.parent.is_none() && ctx.link.is_none()) || id != INCEPTION)
        })
    } else {
        if ctx.infinity != 0
            && ((ctx.infinity == 2 && !ctx.admin) || !processing::safe_stack(stack))
        {
            return false;
        }
        let Some(id) = item_id(stack) else {
            return false;
        };
        storage_config::allows(&id, stack)
            && (tier(&id).is_none() || (ctx.inception && carrier(stack).is_some()))
    }
}
pub(super) fn route(context: &[u8], stack: &[u8]) -> u64 {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return 0;
    };
    if ctx.slots > PAGE_SIZE {
        return 0;
    }
    if processing::craft_index(ctx.page).is_some() {
        return processing::GRID_SLOTS
            .into_iter()
            .filter(|&slot| accepts(context, slot as u8, stack))
            .fold(0, |mask, slot| mask | (1 << slot));
    }
    if ctx.jukebox_slot().is_some() {
        return jukebox::menu_slots(ctx.slots)
            .filter(|&slot| accepts(context, slot as u8, stack))
            .fold(0, |mask, slot| mask | (1 << slot));
    }
    if let Some(kind) = processing::cooking_page_kind(ctx.page)
        && processing::cooking_menu_stack(ctx, 0, stack)
    {
        if !processing::workstation_vanilla_stack(stack) {
            return 1;
        }
        // Fuel has a dedicated destination; the input's recipe is checked
        // against the live world again in the managed change transaction.
        return if crafting::require().is_ok_and(|craft| craft.cooking_fuel(kind, stack).is_some()) {
            2
        } else {
            1
        };
    }
    let slots = if tank::index(ctx.page).is_some() {
        2.min(ctx.slots)
    } else {
        ctx.slots
    };
    (0..slots)
        .filter(|&slot| accepts(context, slot as u8, stack))
        .fold(0, |mask, slot| mask | (1 << slot))
}
/// Re-check both the physical wearer and any selected child before mutating a
/// guest's view. A read-only native screen lease alone never authorizes a write.
pub(super) fn guest_write_allowed(
    world: World<'_>,
    viewer: Entity<'_>,
    ctx: Context,
    holder: Owner,
) -> bool {
    worn::guest_allowed(world, viewer, holder, ctx.root().0, ctx.root().1)
        && (ctx.parent.is_none() || no_foreign_carrier(world, None, ctx.bag))
}

pub(super) fn displayed_cooking_wrapper(ctx: Context, index: usize, stack: &Stack) -> bool {
    ACTIVE.lock().ok().is_some_and(|views| {
        views
            .get(&ctx.root().0)
            .filter(|v| v.context == ctx)
            .and_then(|v| v.bag.as_ref()?.upgrades.get(index))
            .is_some_and(|raw| same_stack(raw, stack))
    })
}

// Only a successful finite singleton removal may first defer the ordinary
// upgrade-page rebuild. Real inserts, swaps of wrappers and other views retain
// their existing admission and immediate redraw behavior.
pub(super) fn single_upgrade_removed(before: &[Stack], after: &[Stack]) -> bool {
    if before.len() != after.len() {
        return false;
    }
    let mut changes = before
        .iter()
        .zip(after)
        .filter(|(old, new)| !same_stack(old, new));
    let Some((Some(raw), None)) = changes.next() else {
        return false;
    };
    single_item_id(raw).is_some_and(|id| upgrade(&id)) && changes.next().is_none()
}

pub(super) fn changed(mut event: ManagedChange<'_>) {
    let Ok(ctx) = serde_json::from_slice::<Context>(event.context) else {
        return;
    };
    if !ctx.owns_change(event.change.inventory, event.change.player_uuid)
        || !active(ctx)
        || ctx.slots > PAGE_SIZE
        || processing::is_choice_page(ctx.page)
    {
        return;
    }
    let world = event.change.world;
    if let Some(holder) = ctx.guest_holder
        && !HOST
            .get()
            .and_then(|host| {
                host.entities
                    .with_entity(world, ctx.owner.entity, |viewer| {
                        ctx.owner.matches(viewer) && guest_write_allowed(world, viewer, ctx, holder)
                    })
            })
            .unwrap_or(false)
    {
        return;
    }
    // Native menu validity may already borrow the viewer's inventory. Only
    // the managed change lends both exact viewer images, including its cursor.
    if ctx.parent.is_some()
        && workstation_page(ctx.page)
        && !no_foreign_carrier(world, None, ctx.bag)
    {
        return;
    }
    let proposed: Vec<_> = event.change.slots().collect();
    if proposed.len() != SLOTS || event.change.overflow().len() != 0 {
        return;
    }
    let indices: Vec<_> = if processing::craft_index(ctx.page).is_some() {
        processing::GRID_SLOTS.to_vec()
    } else if ctx.jukebox_slot().is_some() {
        jukebox::menu_slots(ctx.slots).collect()
    } else {
        (0..ctx.slots).collect()
    };
    let slots: Vec<_> = indices
        .iter()
        .map(|&i| proposed[i].map(<[u8]>::to_vec))
        .collect();
    let Ok(_lock) = STORE_LOCK.lock() else {
        return;
    };
    if !active(ctx) {
        return;
    }
    let world = event.change.world;
    let Some(mut store) = read(world) else {
        return;
    };
    if ctx.placed.is_some() && !store.live_context(world, ctx) {
        return;
    }
    let Some(before) = event.change.before_slots() else {
        return;
    };
    if before.len() != SLOTS {
        return;
    }
    let before: Vec<_> = before.collect();
    let before: Vec<_> = indices
        .iter()
        .map(|&i| before[i].map(<[u8]>::to_vec))
        .collect();
    if let Some(kind) = processing::cooking_page_kind(ctx.page) {
        let Some(bag) = store.recipe_bag_mut(ctx) else {
            return;
        };
        let Some((index, mut state)) = processing::Smelting::on_page(bag, ctx.page) else {
            return;
        };
        if ctx.parent.is_some() && !displayed_cooking_wrapper(ctx, index, &bag.upgrades[index]) {
            return;
        }
        let ordinary_manual = state.automatic.is_none()
            && ctx.parent.is_none()
            && ctx.placed.is_none()
            && ctx.link.is_none()
            && ctx.guest_holder.is_none()
            && !ctx.admin
            && ctx.infinity == 0
            && bag.infinity() == 0
            && !bag.has_inception()
            && !bag.has_children();
        let registered = processing::ordinary_registered_cooking_context(ctx)
            && registered_cooking_main(ctx)
            && processing::ordinary_registered_cooking_bag(bag);
        let Some(take) = state.replace_slots(world, kind, &before, &slots, registered) else {
            return;
        };
        let manual_result = ordinary_manual
            && take.result_taken
            && inventory_menu::require_return_slot().is_ok_and(|slot| slot.slot(&event).is_none());
        let live_recipes: Vec<_> = if manual_result {
            crafting::require().ok().map_or_else(Vec::new, |craft| {
                take.recipes
                    .keys()
                    .filter(|id| craft.cooking_experience_by_id(world, id).is_some())
                    .map(String::as_str)
                    .collect()
            })
        } else {
            Vec::new()
        };
        let Some(raw) = bag.upgrades[index]
            .as_deref()
            .and_then(|raw| state.encode(raw))
        else {
            return;
        };
        bag.upgrades[index] = Some(raw);
        let snapshot = bag.clone();
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit_experience(key, &bytes, take.xp)
        {
            if manual_result && !live_recipes.is_empty() {
                // The existing Host derives actual paid removed counts from
                // this committed change, then publishes after the native
                // menu installs its live player image and releases its lock.
                event.record_cooking_result(&[2], &live_recipes);
            }
            if let Ok(mut views) = ACTIVE.lock()
                && let Some(view) = views.get_mut(&ctx.root().0)
                && view.context == ctx
            {
                view.bag = Some(snapshot);
                view.projection[..3].clone_from_slice(&slots);
            }
        }
        return;
    }
    if let Some(index) = processing::stone_index(ctx.page) {
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::Stonecutter::decode(raw) else {
            return;
        };
        if !state.replace_input(&before[0], &slots[0]) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = processing::smith_index(ctx.page) {
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::Smithing::decode(raw) else {
            return;
        };
        let Ok(craft) = crafting::require() else {
            return;
        };
        if !state.replace_inputs(&before, &slots, |role, raw| {
            craft.smithing_ingredient(world, role, raw)
        }) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = processing::craft_index(ctx.page) {
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::CraftGrid::decode(raw) else {
            return;
        };
        if !state.replace_inputs(&before, &slots) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = processing::anvil_index(ctx.page) {
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::Anvil::decode(raw) else {
            return;
        };
        if !state.replace_inputs(&before, &slots) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = tank::index(ctx.page) {
        let Some(bag) = store.recipe_bag_mut(ctx) else {
            return;
        };
        let Some(raw) = bag.upgrades.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        let Some(mut state) = tank::Tank::decode(raw) else {
            return;
        };
        if before.len() != 4
            || slots.len() != 4
            || !before
                .iter()
                .zip(&state.slots)
                .all(|(a, b)| same_stack(a, b))
            || slots.iter().enumerate().any(|(i, s)| {
                !same_stack(s, &state.slots[i])
                    && s.as_deref()
                        .is_some_and(|raw| !state.accepts_change(i, raw, state.slots[i].as_deref()))
            })
        {
            return;
        }
        state.slots.clone_from_slice(&slots);
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
        {
            event.change.commit(key, &bytes);
        }
        return;
    }
    if let Some(index) = battery::index(ctx.page) {
        let Some(bag) = store.recipe_bag_mut(ctx) else {
            return;
        };
        let Some(raw) = bag.upgrades.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        let Some(mut state) = battery::Battery::decode(raw) else {
            return;
        };
        if before.len() != 2
            || slots.len() != 2
            || !before
                .iter()
                .zip(&state.slots)
                .all(|(a, b)| same_stack(a, b))
            || slots.iter().zip(&before).any(|(new, old)| {
                !same_stack(new, old) && new.as_deref().is_some_and(|raw| !battery::accepts(raw))
            })
        {
            return;
        }
        state.slots.clone_from_slice(&slots);
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
        {
            event.change.commit(key, &bytes);
        }
        return;
    }
    if let Some(index) = ctx.jukebox_slot() {
        if !store.live_context(world, ctx) {
            return;
        }
        let canonical = store.canonical(ctx.bag);
        let Some(raw) = store
            .bags
            .get_mut(&canonical)
            .and_then(|bag| bag.upgrades.get_mut(index))
            .and_then(Option::as_mut)
        else {
            return;
        };
        let Some(mut state) = jukebox::Jukebox::load(raw) else {
            return;
        };
        if before.len() != state.discs.len()
            || !before
                .iter()
                .zip(&state.discs)
                .all(|(a, b)| same_stack(a, b))
            || !state.replace_discs(&slots)
        {
            return;
        }
        let Some(replacement) = state.save(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
        {
            event.change.commit(key, &bytes);
        }
        return;
    }
    if !store.matches_page(ctx, &before) {
        if ctx.link.is_some() {
            queue_root(world, ctx.owner, ctx.root().0, ctx.root().1);
        }
        return;
    }
    if !store.valid_change(ctx, &slots) {
        return;
    }
    let canonical = store.canonical(ctx.bag);
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return;
    };
    if ctx.page == UPGRADES
        && bag.infinity() == 0
        && infinity_mode(&slots) != 0
        && HOST.get().is_none_or(|host| {
            bag.items
                .iter()
                .flatten()
                .any(|raw| !processing::fits_native(raw, host.stacks))
        })
    {
        return;
    }
    if ctx.page == UPGRADES
        && !stack_effects::permits_upgrade_change(bag, &slots, |raw| {
            moddedmc_api::stacks::require()
                .ok()?
                .info(raw)
                .map(|info| info.max_count)
        })
    {
        return;
    }
    if !bag.valid() || bag.tier != ctx.tier || !bag.replace_page(ctx.page, &slots) {
        return;
    }
    let Some(&key) = KEY.get() else {
        return;
    };
    if ctx.page != UPGRADES
        && ctx.link.is_none()
        && let Some(host) = HOST.get()
    {
        processing::schedule_gui_void(bag, ctx.page, &before, &slots, &host.stacks);
        processing::schedule_gui_compaction(world, bag, ctx.page, &before, &slots);
    }
    let snapshot = bag.clone();
    let mut trial = snapshot.clone();
    let auto = ctx.page != UPGRADES
        && ctx.link.is_none()
        && (processing::filtered_void(&mut trial)
            | processing::automatic_compaction(world, &mut trial));
    let upgrades_changed = ctx.page == UPGRADES
        && before
            .iter()
            .zip(&slots)
            .any(|(old, new)| !same_stack(old, new));
    let defer_redraw = ctx.can_defer_upgrade_redraw() && snapshot.infinity() == 0;
    let removed_upgrade = defer_redraw && single_upgrade_removed(&before, &slots);
    if let Some(bytes) = store.encode()
        && event.change.commit(key, &bytes)
    {
        let mut pending_redraw = false;
        if let Ok(mut views) = ACTIVE.lock()
            && let Some(view) = views.get_mut(&ctx.root().0)
            && view.context == ctx
        {
            // The existing paid transaction already removed the real upgrade.
            // Keep the old controls inert until the player empties the cursor;
            // no player edit or returned-stack synthesis is performed here.
            view.pending_upgrade_redraw =
                defer_redraw && (view.pending_upgrade_redraw || removed_upgrade);
            pending_redraw = view.pending_upgrade_redraw;
            view.bag = Some(snapshot);
            view.projection[..ctx.slots].clone_from_slice(&slots);
            if ctx.page == processing::PAGE {
                view.processing_slots = Some(slots);
            }
        }
        if auto || upgrades_changed {
            if pending_redraw {
                queue_upgrade_redraw(world, ctx);
            } else {
                queue(
                    world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(ctx.page),
                    },
                );
            }
        }
    }
}
pub(super) fn backpack_screen_slots(
    page: u8,
    access: &[Access],
    controls: &[Control],
    stacks: &[Stack],
    cursor_controls: u64,
) -> Vec<moddedmc_api::native_screen::Slot> {
    use moddedmc_api::native_screen::{Role, Slot};

    let control_slots = controls
        .iter()
        .fold(0u64, |mask, control| mask | (1 << control.slot));
    access
        .iter()
        .zip(stacks)
        .enumerate()
        .filter_map(|(index, (access, stack))| {
            let bit = 1 << index;
            let role = if control_slots & bit != 0 {
                if cursor_controls & bit != 0 {
                    Role::CursorControl
                } else {
                    Role::Control
                }
            } else if access.insert {
                if processing::craft_index(page).is_some()
                    && processing::GRID_SLOTS.contains(&index)
                {
                    Role::Input
                } else {
                    Role::Storage
                }
            } else if access.take {
                Role::Result
            } else if stack.is_some() {
                Role::Display
            } else {
                return None;
            };
            Some(Slot {
                index: index as u8,
                role,
                x: 8 + (index % 9) as u16 * 18,
                y: 30 + (index / 9) as u16 * 18,
            })
        })
        .collect()
}
