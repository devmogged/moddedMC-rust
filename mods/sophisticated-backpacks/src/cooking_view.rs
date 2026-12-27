//! Native cooking views and carrier-driven processing projection.
use super::*;

/// Passive work is driven by the carrier, not by the player looking at the
/// menu. An admitted guest receives updates for the actual worn cooking screen.
fn cooking_view_of(ctx: Context, carrier: Owner) -> bool {
    match ctx.guest_holder {
        Some(wearer) => wearer == carrier && processing::cooking_page_kind(ctx.page).is_some(),
        None => ctx.owner == carrier,
    }
}

fn exclusive_linked_cooking_view(
    store: &Store,
    id: u64,
    owner: Owner,
    link: linked::View,
    contexts: impl IntoIterator<Item = Context>,
) -> bool {
    let mut matching = contexts
        .into_iter()
        .filter(|ctx| store.view_uses_bank(*ctx, link.canonical));
    matching.next().is_some_and(|ctx| {
        ctx.bag == id
            && cooking_view_of(ctx, owner)
            && ctx.link == Some(link)
            && store.valid_context(ctx)
            && (processing::cooking_page_kind(ctx.page).is_some()
                || (ctx.page < UPGRADES
                    && store
                        .bags
                        .get(&link.canonical)
                        .is_some_and(|bag| processing::cooking_upgrade(bag).is_some())))
    }) && matching.next().is_none()
}

pub(super) fn cooking_projection_page(page: u8) -> bool {
    page <= UPGRADES || page == processing::PAGE || processing::cooking_page_kind(page).is_some()
}

fn cooking_projection_slots(bag: &Bag, ctx: Context) -> Option<Vec<Stack>> {
    if processing::cooking_page_kind(ctx.page).is_some() {
        return Some(
            processing::Smelting::on_page(bag, ctx.page)?
                .1
                .slots
                .to_vec(),
        );
    }
    Some(bag.page(ctx.page)?.to_vec())
}

// The live view can show a child while processing is driven by its root.
// Reject stale preimages before publishing any of the participating bags.
fn cooking_view_projection(
    before: &Bag,
    after: &Bag,
    ctx: Context,
    projection: &[Stack],
) -> Option<Option<Vec<Stack>>> {
    if !cooking_projection_page(ctx.page) {
        return Some(None);
    }
    let old = cooking_projection_slots(before, ctx)?;
    let new = cooking_projection_slots(after, ctx)?;
    if old.len() != ctx.slots || new.len() != ctx.slots || projection.len() != SLOTS {
        return None;
    }
    if !old.iter().zip(projection).all(|(a, b)| same_stack(a, b)) {
        return None;
    }
    if old.iter().zip(&new).all(|(a, b)| same_stack(a, b)) {
        return Some(None);
    }
    let mut replacement = projection.to_vec();
    replacement[..ctx.slots].clone_from_slice(&new);
    Some(Some(replacement))
}

fn cooking_member_views_clear(
    root: u64,
    members: &[u64],
    contexts: impl IntoIterator<Item = Context>,
) -> bool {
    contexts.into_iter().all(|ctx| {
        ctx.root().0 == root || (!members.contains(&ctx.root().0) && !members.contains(&ctx.bag))
    })
}

/// Direct ordinary auto cookers keep one stable upgrade-slot layout while
/// their private timers change. No new entitlement: the caller proves the
/// actual direct-main carrier and exact one-bank member image first.
fn direct_auto_upgrade_timer_view(
    context: Context,
    before: &Bag,
    after: &Bag,
    direct_main: bool,
) -> bool {
    direct_main
        && context.page == UPGRADES
        && processing::ordinary_registered_cooking_context(context)
        && [before, after].into_iter().all(|bag| {
            processing::ordinary_registered_cooking_bag(bag)
                && bag
                    .upgrades
                    .iter()
                    .flatten()
                    .any(|raw| processing::auto_cooking_kind(raw).is_some())
        })
}

pub(super) fn tick_cooking(
    world: World<'_>,
    host: &Host,
    owner: Owner,
    id: u64,
    tier: u8,
    placed: Option<Context>,
    carried: Option<&moddedmc_api::player_transactions::InventorySnapshot>,
) -> u32 {
    let Some(&key) = KEY.get() else { return 0 };
    let Some(lock) = STORE_LOCK.lock().ok() else {
        return 0;
    };
    let Some(before) = host.saved.read(&world, key) else {
        return 0;
    };
    let Some(mut store) = Store::decode(&before) else {
        return 0;
    };
    if let Some(ctx) = placed {
        if !store.live_context(world, ctx)
            || !store
                .placed
                .get(&id)
                .is_some_and(|p| pump::live_endpoint(world, &store, id, p))
            || !active(ctx)
        {
            return 0;
        }
    } else if store.root_lockout(id, tier).is_some()
        || !carried.is_some_and(|snapshot| {
            unique_carrier(
                snapshot
                    .slots
                    .iter()
                    .chain(worn::bags(world, &owner.uuid).iter().map(|bag| &bag.raw)),
                id,
                tier,
            ) && !stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
        })
    {
        return 0;
    }
    let linked = store.group_view(id, tier);
    let (context, screen, before_projection, contexts) = {
        let Ok(views) = ACTIVE.lock() else { return 0 };
        let Some(view) = views.get(&id) else { return 0 };
        let ctx = view.context;
        if !cooking_view_of(ctx, owner)
            || ctx.root().0 != id
            || !store.live_context(world, ctx)
            || placed.is_some_and(|placed| placed != ctx)
        {
            return 0;
        }
        // Closed linked archives are already processed by tick_closed_containers.
        // An open cooking tab or sole native storage view must update its
        // projection; never tick through competing linked endpoints.
        if linked.is_some_and(|link| {
            !exclusive_linked_cooking_view(
                &store,
                id,
                owner,
                link,
                views.values().map(|view| view.context),
            )
        }) {
            return 0;
        }
        (
            ctx,
            view.screen,
            view.projection.clone(),
            views.values().map(|view| view.context).collect::<Vec<_>>(),
        )
    };
    let canonical = store.canonical(id);
    let displayed = store.canonical(context.bag);
    let Some(before_view) = store.bags.get(&displayed).cloned() else {
        return 0;
    };
    let members = if linked.is_none() && cooking_projection_page(context.page) {
        let mut members = carried.map_or_else(
            || inception::members(&store, id),
            |snapshot| inception::held_members(&store, id, snapshot),
        );
        members.retain(|&member| {
            member == id
                || (no_foreign_carrier(world, None, member)
                    && cooking_member_views_clear(id, &[member], contexts.iter().copied()))
        });
        members
    } else {
        vec![canonical]
    };
    if cooking_projection_page(context.page) && !members.contains(&displayed) {
        return 0;
    }
    let mut changed = false;
    let mut xp = 0u32;
    for member in inception::upgrade_bags(&members) {
        let Some(bag) = store.bags.get_mut(&member) else {
            return 0;
        };
        if bag.infinity() != 0 {
            continue;
        }
        changed |= processing::filtered_void(bag);
        if placed.is_none() {
            let (cooked, earned) = processing::cooking_tick(world, bag, 20);
            changed |= cooked;
            xp = xp.saturating_add(earned);
        }
        let registered = member == id
            && processing::ordinary_registered_cooking_context(context)
            && carried.is_some_and(|snapshot| direct_main_image(&snapshot.slots, id, tier));
        changed |=
            processing::smelting_tick_ordered(world, &mut store, member, &members, 20, registered);
        if placed.is_some()
            && let Some(bag) = store.bags.get_mut(&member)
        {
            changed |= processing::automatic_compaction(world, bag);
        }
    }
    if !changed {
        return 0;
    }
    let Some(snapshot) = store.bags.get(&displayed).cloned() else {
        return 0;
    };
    let native_view = processing::native_cooking_view(&before_view);
    let status = processing::Smelting::on_page(&snapshot, context.page)
        .map(|(_, state)| state.screen_status());
    let Some(projection) =
        cooking_view_projection(&before_view, &snapshot, context, &before_projection)
    else {
        return 0;
    };
    // Installed automatic cookers change private timers even when idle.
    // Retain the existing placed-child seam and the exact direct ordinary
    // single-auto view; all other contexts retain their original redraw.
    let fixed_direct_auto = direct_auto_upgrade_timer_view(
        context,
        &before_view,
        &snapshot,
        members.as_slice() == [id]
            && carried.is_some_and(|image| direct_main_image(&image.slots, id, tier)),
    );
    let fixed_cooking_upgrades = context.page == UPGRADES
        && ((context.placed.is_some() && context.parent.is_some()) || fixed_direct_auto)
        && context.guest_holder.is_none()
        && context.link.is_none()
        && linked.is_none()
        && context.infinity == 0
        && before_view.upgrades.len() == context.slots
        && snapshot.upgrades.len() == context.slots
        && before_view
            .upgrades
            .iter()
            .zip(&snapshot.upgrades)
            .all(|(before, after)| processing::same_cooking_upgrade_projection(before, after));
    drop(lock);
    // The native managed view lock precedes STORE_LOCK, as it does for click
    // transactions. Compare the exact backing preimage again inside the callback.
    let persist = || {
        let Ok(_lock) = STORE_LOCK.lock() else {
            return false;
        };
        let Ok(mut views) = ACTIVE.lock() else {
            return false;
        };
        if !views.get(&id).is_some_and(|view| {
            view.context == context
                && view.projection.len() == before_projection.len()
                && view
                    .projection
                    .iter()
                    .zip(&before_projection)
                    .all(|(a, b)| same_stack(a, b))
        }) || !cooking_member_views_clear(id, &members, views.values().map(|view| view.context))
            || linked.is_some_and(|link| {
                !exclusive_linked_cooking_view(
                    &store,
                    id,
                    owner,
                    link,
                    views.values().map(|view| view.context),
                )
            })
            || !store.live_context(world, context)
            || host.saved.read(&world, key).as_deref() != Some(before.as_slice())
            || !write(world, &store)
        {
            return false;
        }
        if let Some(view) = views.get_mut(&id) {
            view.bag = Some(snapshot);
            if let Some(projection) = &projection {
                view.projection.clone_from(projection);
                if view.context.page == processing::PAGE {
                    view.processing_slots = Some(projection[..view.context.slots].to_vec());
                }
            }
        }
        true
    };
    let storage_page = context.page < UPGRADES || context.page == processing::PAGE;
    let wide_projection = storage_page && (linked.is_some() || !native_view);
    let native_projection = storage_page
        || processing::cooking_page_kind(context.page).is_some()
        || fixed_cooking_upgrades;
    let committed = if native_projection && let Some(projection) = &projection {
        let Some(&kind) = KIND.get() else { return 0 };
        let ctx = context;
        let mut access = vec![
            Access {
                take: false,
                insert: false
            };
            SLOTS
        ];
        access[..ctx.slots].fill(Access {
            take: true,
            insert: true,
        });
        if processing::cooking_page_kind(ctx.page).is_some() {
            access[2].insert = false;
        }
        if fixed_cooking_upgrades {
            // Do not apply a live replacement to a retired owner view. The
            // store lock is already released, before querying the native menu.
            if !host
                .entities
                .with_entity_uuid(world, ctx.owner.uuid, |actual, entity| {
                    actual.id() == world.id()
                        && ctx.owner.matches(entity)
                        && (!fixed_direct_auto || direct_main_carrier(entity, id, tier))
                        && entity.as_player().is_some_and(|viewer| {
                            host.cursor.get(&viewer, kind, ctx.menu).is_some()
                        })
                })
                .unwrap_or(false)
            {
                return 0;
            }
            // Match the original conversion page's singleton upgrade limits
            // and non-admin exclusion; the existing controls stay in place.
            let mut limits = [0; SLOTS];
            limits[..ctx.slots].fill(1);
            if !ctx.admin {
                for (slot, raw) in before_view.upgrades.iter().enumerate() {
                    if raw.as_deref().is_some_and(admin_infinity) {
                        access[slot] = Access {
                            take: false,
                            insert: false,
                        };
                    }
                }
            }
            host.menus
                .mutate_wide(world, kind, ctx.menu, &access, projection, &limits, persist)
        } else if wide_projection {
            host.menus.mutate_wide(
                world,
                kind,
                ctx.menu,
                &access,
                projection,
                &[0; SLOTS],
                persist,
            )
        } else {
            host.menus
                .mutate(world, kind, ctx.menu, &access, projection, persist)
        }
    } else {
        persist()
    };
    if committed && let (Some(text), Some(screen)) = (&status, screen) {
        host.entities
            .with_entity_uuid(world, context.owner.uuid, |_, entity| {
                if let Some(player) = entity.as_player() {
                    host.screens.update(
                        &player,
                        screen,
                        moddedmc_api::native_screen::State {
                            text,
                            ..Default::default()
                        },
                    );
                }
            });
    }
    if committed && !native_projection && projection.is_some() {
        queue(
            world,
            context.owner,
            OpenRequest::From {
                context,
                destination: Destination::Page(context.page),
            },
        );
    }
    if committed { xp } else { 0 }
}

#[cfg(test)]
mod auto_upgrade_timer_tests {
    use super::*;

    #[test]
    fn only_direct_ordinary_single_auto_view_gets_timer_stability() -> Result<(), &'static str> {
        let profile = tier_config::Profile::release(5).ok_or("netherite profile")?;
        let mut before = Bag::with_profile(5, profile);
        before.upgrades[0] = marker("sophisticatedbackpacks:auto_smelting_upgrade");
        let after = before.clone();
        let context = Context {
            bag: 1,
            owner: Owner {
                entity: 1,
                uuid: [1; 16],
            },
            tier: 5,
            page: UPGRADES,
            menu: 1,
            slots: before.upgrades.len(),
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
            guest_holder: None,
        };
        assert!(direct_auto_upgrade_timer_view(context, &before, &after, true));
        assert!(!direct_auto_upgrade_timer_view(context, &before, &after, false));
        let restricted = [
            Context { admin: true, ..context },
            Context { infinity: 1, ..context },
            Context { inception: true, ..context },
            Context { page: 0, ..context },
            Context { guest_holder: Some(context.owner), ..context },
        ];
        for ctx in restricted {
            assert!(!direct_auto_upgrade_timer_view(ctx, &before, &after, true));
        }
        let mut manual = before.clone();
        manual.upgrades[0] = marker("sophisticatedbackpacks:smelting_upgrade");
        assert!(!direct_auto_upgrade_timer_view(context, &manual, &manual, true));
        assert!(!direct_auto_upgrade_timer_view(context, &before, &manual, true));
        let mut several = before.clone();
        several.upgrades[1] = marker("sophisticatedbackpacks:pickup_upgrade");
        assert!(!direct_auto_upgrade_timer_view(context, &several, &several, true));
        let mut removed = after.clone();
        removed.upgrades[0] = None;
        assert!(!direct_auto_upgrade_timer_view(context, &before, &removed, true));
        Ok(())
    }
}
