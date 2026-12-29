//! Automatic carried, placed and closed backpack upgrade tick responsibilities.

use super::{
    ACTIVE, Host, LINKED_PROCESSING, Owner, STORE_LOCK, alchemy, battery, closed_root,
    complete_held_tier,
    cooking_view::{cooking_projection_page, tick_cooking},
    feeding, has_unique_loaded_carrier, inception, nerfs, no_foreign_carrier, player_bags,
    processing, pump, read, read_shared, single_bag, stack_bag,
    store_cache::StoreFlags,
    tank, worn, write, xp,
};
use moddedmc_api::{content::World, entities::Entity};
use std::collections::HashMap;

pub(super) fn carried_upgrades(
    world: World<'_>,
    host: &Host,
    cooking: bool,
    now: u64,
    flags: StoreFlags,
) {
    if !flags.has_bags {
        return;
    }
    let mut carriers = HashMap::<u64, Option<(Owner, u8)>>::new();
    for entity_id in host.entities.players(world) {
        host.entities.with_entity(world, entity_id, |entity| {
            let Some(owner) = Owner::capture(entity) else {
                return;
            };
            for raw in player_bags(world, entity) {
                let Some((id, _)) = stack_bag(&raw) else {
                    continue;
                };
                let candidate = single_bag(&raw).map(|(_, tier)| (owner, tier));
                carriers
                    .entry(id)
                    .and_modify(|value| *value = None)
                    .or_insert(candidate);
            }
        });
    }
    for (id, candidate) in carriers {
        let Some((owner, tier)) = candidate else {
            continue;
        };
        host.entities.with_entity(world, owner.entity, |entity| {
            if !owner.matches(entity) || !has_unique_loaded_carrier(world, entity, id, tier) {
                return;
            }
            let _ = complete_held_tier(world, host, entity, id, tier);
            if !nerfs::active_carrier(world, entity, id, tier) {
                return;
            }
            if flags.has_xp_pump {
                xp::tick(world, entity, id, tier);
            }
            if flags.has_feeding {
                feeding::tick(world, entity, id, tier, now);
            }
            if flags.has_alchemy {
                alchemy::tick(world, entity, id, tier, now);
            }
            if flags.has_pump {
                pump::tick(world, entity, id, tier, now);
            }
            if flags.has_processing || (cooking && flags.has_cooking) {
                let closed = closed_root(host, world, entity, id);
                if flags.has_processing && closed == Some(true) {
                    tick_closed_containers(world, host, entity, id, tier, now);
                }
                let xp = if cooking && flags.has_cooking && closed == Some(false) {
                    host.transfers.snapshot(entity).map_or(0, |snapshot| {
                        tick_cooking(world, host, owner, id, tier, None, Some(&snapshot))
                    })
                } else {
                    0
                };
                if xp > 0
                    && let Some(player) = entity.as_player()
                {
                    let p = player.position();
                    let _ = host.mobs.award_experience(world, [p.x, p.y, p.z], xp);
                }
            }
        });
    }
}

pub(super) fn tick_placed_processing(world: World<'_>, host: &Host, now: u64) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.lock() else {
        return;
    };
    let Some(shared) = read_shared(world) else {
        return;
    };
    let live_placed: Vec<u64> = shared
        .placed
        .iter()
        .filter(|&(&id, placement)| {
            placement.dimension == dimension && pump::live_endpoint(world, &shared, id, placement)
        })
        .map(|(&id, _)| id)
        .collect();
    if live_placed.is_empty() {
        return;
    }
    let mut store = (*shared).clone();
    drop(shared);
    let mut changed = false;
    let mut open_cooking = Vec::new();
    for id in live_placed {
        let linked = store.group_view(id, 0);
        let canonical = store.canonical(id);
        let Ok(views) = ACTIVE.lock() else { return };
        let active_context = views.get(&id).map(|view| view.context);
        let active_page = active_context.map(|ctx| ctx.page);
        if linked.is_some()
            && views.values().any(|view| {
                view.context.root().0 != id && store.view_uses_bank(view.context, canonical)
            })
        {
            continue;
        }
        drop(views);
        if linked.is_some() && active_context.is_none() {
            let Ok(mut processed) = LINKED_PROCESSING.lock() else {
                return;
            };
            let server_tick = moddedmc_api::tick_count();
            if processed.0 != server_tick {
                processed.0 = server_tick;
                processed.1.clear();
            }
            if !processed.1.insert(canonical) {
                continue;
            }
        }
        if now.is_multiple_of(20)
            && let Some(ctx) = active_context
            && ctx.placed.is_some()
        {
            open_cooking.push(ctx);
        }
        // A child view shares the parent's admission. Never independently
        // mutate that archive while its native projection is open.
        if active_context.is_some_and(|ctx| ctx.parent.is_some() || ctx.link.is_some()) {
            continue;
        }
        let mut members = if linked.is_some() {
            vec![canonical]
        } else {
            inception::members(&store, id)
        };
        members.retain(|&member| {
            member == canonical
                || (no_foreign_carrier(world, None, member)
                    && ACTIVE
                        .lock()
                        .is_ok_and(|views| !views.contains_key(&member)))
        });
        for member in inception::upgrade_bags(&members) {
            let mut cook = false;
            if let Some(bag) = store.bags.get_mut(&member) {
                let page = (member == id).then_some(active_page).flatten();
                changed |= battery::process_bag_except(bag, page.and_then(battery::index))
                    | tank::process_bag_except(bag, now, page.and_then(tank::index));
                if member != id || active_page.is_none() {
                    changed |= processing::automatic_compaction(world, bag);
                    if now.is_multiple_of(20)
                        && bag.infinity() == 0
                        && !active_page.is_some_and(cooking_projection_page)
                    {
                        changed |= processing::filtered_void(bag);
                        cook = true;
                    }
                }
            }
            if cook {
                changed |=
                    processing::smelting_tick_ordered(world, &mut store, member, &members, 20);
            }
        }
    }
    if changed {
        write(world, &store);
    }
    drop(_lock);
    // Live menus must publish cooking slot changes through the native menu
    // transaction, never by independently rewriting the backing archive.
    for ctx in open_cooking {
        let (root, tier) = ctx.root();
        tick_cooking(world, host, ctx.owner, root, tier, Some(ctx), None);
    }
}

fn tick_closed_containers(
    world: World<'_>,
    host: &Host,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    now: u64,
) -> Option<bool> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    if ACTIVE.lock().ok()?.contains_key(&id) {
        return None;
    }
    let mut store = read(world)?;
    if store.root_lockout(id, tier).is_some() {
        return None;
    }
    let snapshot = host.transfers.snapshot(entity)?;
    if !worn::unique(world, entity, &snapshot.slots, id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return None;
    }
    let linked = store.group_view(id, tier);
    let members = if let Some(view) = linked {
        // A different endpoint may have an open menu over the same archive.
        // Do not change its slot preimages through a closed endpoint.
        if store.any_view_uses_bank(
            view.canonical,
            ACTIVE.lock().ok()?.values().map(|active| active.context),
        ) {
            return None;
        }
        let mut processed = LINKED_PROCESSING.lock().ok()?;
        let server_tick = moddedmc_api::tick_count();
        if processed.0 != server_tick {
            processed.0 = server_tick;
            processed.1.clear();
        }
        if !processed.1.insert(view.canonical) {
            return Some(false);
        }
        vec![view.canonical]
    } else {
        let mut members = inception::held_members(&store, id, &snapshot);
        members.retain(|&member| {
            member == id
                || (no_foreign_carrier(world, None, member)
                    && ACTIVE
                        .lock()
                        .is_ok_and(|views| !views.contains_key(&member)))
        });
        members
    };
    // Transfers stay within the same archive record, so no external participant
    // needs a separate commit. Nested upgrades tick with the parent's carrier.
    let mut changed = false;
    let mut xp = 0u32;
    for member in inception::upgrade_bags(&members) {
        let bag = store.bags.get_mut(&member)?;
        changed |= battery::process_bag(bag)
            | tank::process_bag(bag, now)
            | processing::automatic_compaction(world, bag);
        if now.is_multiple_of(20) && bag.infinity() == 0 {
            changed |= processing::filtered_void(bag);
            let (cooked, earned) = if member == id && linked.is_none() {
                processing::cooking_tick(world, bag, 20)
            } else {
                (false, 0)
            };
            changed |= cooked;
            xp = xp.saturating_add(earned);
            changed |= processing::smelting_tick_ordered(world, &mut store, member, &members, 20);
            if member != id || linked.is_some() {
                let (cooked, earned) =
                    processing::cooking_tick(world, store.bags.get_mut(&member)?, 20);
                changed |= cooked;
                xp = xp.saturating_add(earned);
            }
        }
    }
    let committed = changed && write(world, &store);
    drop(_lock);
    if committed
        && xp > 0
        && let Some(player) = entity.as_player()
    {
        let p = player.position();
        let _ = host.mobs.award_experience(world, [p.x, p.y, p.z], xp);
    }
    Some(committed)
}
