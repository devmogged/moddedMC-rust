//! Feeding upgrades: persistent food filters, hunger policy and retry intervals.
use super::*;
use moddedmc_api::stacks::{FoodInfo, StacksExtension};
use moddedmc_api::{Pos, interaction::FoodArchiveResult};

mod registered_food;

type Schedule = HashMap<(usize, u64, usize), u64>;
static NEXT: LazyLock<Mutex<Schedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn candidate(
    items: &[Stack],
    hunger: u8,
    health: f32,
    max_health: f32,
    policy: player_upgrades::Feeding,
    inspect: impl Fn(&[u8], &[u8]) -> Option<FoodInfo>,
) -> Option<(usize, FoodInfo, Stack)> {
    items.iter().enumerate().find_map(|(slot, stack)| {
        let raw = stack.as_deref()?;
        let id = item_id(raw)?;
        let mut fields = stack_fields(raw)?;
        let count = stack_count(raw)?;
        fields.insert("count".into(), Value::Int(1));
        let single = fastnbt::to_bytes(&fields).ok()?;
        let food = inspect(raw, &single)?;
        if !(1..=255).contains(&food.nutrition)
            || !food.saturation.is_finite()
            || food.saturation < 0.0
            || !policy.admits(&id, food, hunger, health, max_health)
        {
            return None;
        }
        let remaining = if count == 1 {
            None
        } else {
            fields.insert("count".into(), Value::Int(count - 1));
            Some(fastnbt::to_bytes(&fields).ok()?)
        };
        Some((slot, food, remaining))
    })
}

// Native rejection advances to the next food. A persistence failure stops the search.
fn try_candidates(
    store: &mut Store,
    sources: &[u64],
    select: impl Fn(&Bag, usize) -> Option<(usize, FoodInfo, Stack)>,
    mut attempt: impl FnMut(&mut Store, u64, usize, FoodInfo, Stack) -> Option<bool>,
) -> bool {
    for &id in sources {
        let mut offset = 0;
        while let Some((relative, food, remaining)) = store.bags.get(&id).and_then(|bag| {
            let (relative, food, remaining) = select(bag, offset)?;
            // Infinity storage exposes food without consuming its saved seed.
            let remaining = if bag.infinity() != 0 {
                bag.items[offset + relative].clone()
            } else {
                remaining
            };
            Some((relative, food, remaining))
        }) {
            let slot = offset + relative;
            match attempt(store, id, slot, food, remaining) {
                Some(true) => return true,
                Some(false) => offset = slot + 1,
                None => return false,
            }
        }
    }
    false
}

fn installed(bag: &Bag) -> Vec<(usize, filters::Filter)> {
    if bag.infinity() != 0 {
        return Vec::new();
    }
    bag.upgrades
        .iter()
        .enumerate()
        .filter_map(|(slot, raw)| {
            let raw = raw.as_deref()?;
            if filters::kind(raw)?.0 != filters::Kind::Feeding {
                return None;
            }
            let filter = filters::Filter::read(raw)?;
            filter.enabled.then_some((slot, filter))
        })
        .collect()
}

pub(super) fn tick(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8, now: u64) {
    let Some(host) = HOST.get() else { return };
    let Ok(mut next) = NEXT.lock() else { return };
    next.retain(|(w, _, _), due| *w != world.id() || *due > now);
    let Ok(lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(cached) = read_shared(world) else {
        return;
    };
    if cached.root_lockout(id, tier).is_some()
        || cached.canonical(id) != id
        || !no_foreign_carrier(world, Some(entity), id)
    {
        return;
    }
    if let Some(root_bag) = cached.bags.get(&id)
        && !root_bag
            .upgrades
            .iter()
            .flatten()
            .any(|raw| is_inception(raw))
        && !installed(root_bag)
            .iter()
            .any(|&(slot, _)| !next.contains_key(&(world.id(), id, slot)))
    {
        return;
    }
    let Some(&key) = KEY.get() else { return };
    let Some(Some(mut expected)) = host.transfers.read(world, key) else {
        return;
    };
    let Some(mut store) = STORE_CACHE
        .lock()
        .ok()
        .and_then(|cache| {
            cache
                .get(&world.id())
                .filter(|entry| entry.bytes == expected)
                .map(|entry| entry.store.as_ref().clone())
        })
        .or_else(|| Store::decode(&expected))
    else {
        return;
    };
    if store.root_lockout(id, tier).is_some()
        || store.canonical(id) != id
        || !no_foreign_carrier(world, Some(entity), id)
    {
        return;
    }
    let Some(snapshot) = host.transfers.snapshot(entity) else {
        return;
    };
    if !worn::unique(world, entity, &snapshot.slots, id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return;
    }
    let members = inception::held_passive_members(&store, id, &snapshot, |child| {
        no_foreign_carrier(world, None, child)
    });
    // The native paid-food transaction checks the exact image used by the
    // selector. Do not take a native player lock while holding STORE_LOCK:
    // the player's open menu can already hold that lock on a click.
    drop(lock);
    for upgrade in inception::upgrade_bags(&members) {
        let Some(bag) = store.bags.get(&upgrade) else {
            continue;
        };
        let settings = installed(bag);
        let sources =
            inception::ordered(&store, upgrade, &members, inception::inventories_enabled());
        for (slot, filter) in settings {
            let key = (world.id(), upgrade, slot);
            if next.contains_key(&key) {
                continue;
            }
            let hungry = feed(
                world,
                entity,
                (id, upgrade, &sources),
                &mut store,
                &filter,
                &mut expected,
                None,
            );
            next.insert(key, now.saturating_add(if hungry { 10 } else { 100 }));
        }
    }
}

// Draft against the same archive image and physical carrier that supplied the
// route, without taking the native player lock while holding STORE_LOCK.
fn feed(
    world: World<'_>,
    entity: Entity<'_>,
    route: (u64, u64, &[u64]),
    store: &mut Store,
    filter: &filters::Filter,
    image: &mut Vec<u8>,
    placed: Option<(Pos, &moddedmc_api::content::EntitySnapshot)>,
) -> bool {
    let (root, upgrade_owner, sources) = route;
    // New registered meals are bounded to one ordinary finite unlinked root.
    // Existing nested/linked/vanilla feeding retains its exact admission.
    let ordinary_registered = root == upgrade_owner
        && matches!(sources, [member] if *member == root)
        && store.bags.get(&root).is_some_and(|bag| {
            bag.infinity() == 0
                && store.canonical(root) == root
                && store.group_view(root, bag.tier).is_none()
                && !bag.upgrades.iter().flatten().any(|raw| is_inception(raw))
        });
    // Only the ordinary carried Inception route is changed. The source list
    // is already the admitted, ordered physical parent/child membership.
    let combined_remainder = placed.is_none()
        && sources.len() > 1
        && sources.iter().all(|&member| {
            store.bags.get(&member).is_some_and(|bag| {
                bag.infinity() == 0
                    && store.canonical(member) == member
                    && store.group_view(member, bag.tier).is_none()
            })
        });
    let Some(host) = HOST.get() else { return false };
    let (Ok(inspection), Ok(archive)) = (
        moddedmc_api::stacks::require_inspection(),
        interaction::require_food_archive(),
    ) else {
        return false;
    };
    if host
        .stacks
        .require_extension(StacksExtension::Component)
        .is_err()
    {
        return false;
    }
    let Some(hunger) = inspection.hunger(entity) else {
        return false;
    };
    let Some((health, max_health)) = host.mobs.health(entity) else {
        return false;
    };
    let consumed = health > 0.0
        && host.mobs.game_mode(entity).is_some_and(|mode| mode != 3)
        && try_candidates(
            store,
            sources,
            |bag, offset| {
                candidate(
                    bag.items.get(offset..)?,
                    hunger.food,
                    health,
                    max_health,
                    filter.feeding,
                    |raw, single| {
                        // Preserve the original vanilla food/filter route.
                        if processing::consumable_dose(single) {
                            return (host
                                .stacks
                                .component(single, "minecraft:consumable")
                                .is_some()
                                && filter.matches(
                                    single,
                                    &bag.items,
                                    &bag.settings,
                                    &host.stacks,
                                ) == Some(true))
                            .then(|| inspection.food(single))
                            .flatten();
                        }
                        if !ordinary_registered || host.mobs.game_mode(entity) != Some(0) {
                            return None;
                        }
                        let food = registered_food::inspect(raw, single, host.stacks, inspection)?;
                        (filter.matches(single, &bag.items, &bag.settings, &host.stacks)
                            == Some(true))
                        .then_some(food)
                    },
                )
            },
            |store, id, slot, _, remaining| {
                let consumed =
                    processing::with_amount(store.bags.get(&id)?.items[slot].as_deref()?, 1)?;
                let key = *KEY.get()?;
                let mut next = None;
                let original = store.bags.get(&id)?.clone();
                let mut other_original = None;
                let revision = store.transfer_revision;
                let next_revision = revision.checked_add(1)?;
                let mut plan = |rest: &[u8]| {
                    let mut source = original.clone();
                    source.items[slot].clone_from(&remaining);
                    let give = if rest.is_empty() {
                        false
                    } else if combined_remainder && stack_count(rest) == Some(1) {
                        // FeedingUpgradeWrapper inserts the remainder through
                        // its upgrade-processing inventory, not necessarily
                        // the member that supplied the consumed food.
                        let target = host.stacks.info(rest).and_then(|info| {
                            sources.iter().find_map(|&member| {
                                let bag = if member == id {
                                    &source
                                } else {
                                    store.bags.get(&member)?
                                };
                                transfers::processing_remainder(
                                    bag,
                                    member != upgrade_owner,
                                    rest,
                                    info.max_count,
                                    &host.stacks,
                                )
                                .map(|after| (member, after))
                            })
                        });
                        match target {
                            Some((member, after)) if member == id => {
                                source = after;
                                false
                            }
                            Some((member, after)) => {
                                let prior = std::mem::replace(store.bags.get_mut(&member)?, after);
                                other_original = Some((member, prior));
                                false
                            }
                            // The same native food settlement owns the real
                            // player fallback when no member can accept it.
                            None => true,
                        }
                    } else {
                        !insert_remainder(&mut source, rest, host.stacks)
                    };
                    *store.bags.get_mut(&id)? = source;
                    store.transfer_revision = next_revision;
                    Some((store.encode()?, give))
                };
                let result = if let Some((position, expected)) = placed {
                    let native = interaction::require_placed_consumable_archive_cells().ok()?;
                    let use_info = interaction::require_durable_consumable()
                        .ok()?
                        .describe(&consumed)?;
                    let Some((replacement, return_food)) = plan(&use_info.remainder) else {
                        *store.bags.get_mut(&id)? = original;
                        store.transfer_revision = revision;
                        return None;
                    };
                    let cells = [moddedmc_api::multi_entity_cas::Participant {
                        position,
                        expected,
                        replacement: &expected.nbt,
                    }];
                    if native.finish(
                        world,
                        entity,
                        &consumed,
                        &cells,
                        moddedmc_api::block_output::ArchiveEdit {
                            key,
                            expected: Some(image),
                            replacement: &replacement,
                        },
                        return_food,
                    ) {
                        next = Some(replacement);
                        FoodArchiveResult::Applied
                    } else {
                        FoodArchiveResult::Rejected
                    }
                } else {
                    archive.finish(world, entity, &consumed, key, image, |rest| {
                        let (after, give) = plan(rest)?;
                        next = Some(after.clone());
                        Some((after, give))
                    })
                };
                if result == FoodArchiveResult::Applied {
                    *image = next?;
                    queue_cargo_refresh(world, store, id);
                    if let Some((member, _)) = other_original {
                        queue_cargo_refresh(world, store, member);
                    }
                    return Some(true);
                }
                *store.bags.get_mut(&id)? = original;
                if let Some((member, before)) = other_original {
                    *store.bags.get_mut(&member)? = before;
                }
                store.transfer_revision = revision;
                (result != FoodArchiveResult::SaveFailed
                    && host.saved.read(&world, key).as_ref() == Some(&*image))
                .then_some(false)
            },
        );
    let after = inspection
        .hunger(entity)
        .map_or(hunger.food, |value| value.food);
    player_upgrades::feeding_cooldown(consumed, after) == 10
}

fn insert_remainder(
    bag: &mut Bag,
    remainder: &[u8],
    stacks: moddedmc_api::stacks::ItemStacks,
) -> bool {
    if bag.infinity() != 0 {
        return false;
    }
    let mut items = bag.items.clone();
    if processing::insert(&mut items, remainder, |raw| {
        stacks.info(raw).map(|info| info.max_count)
    })
    .is_none()
    {
        return false;
    }
    bag.items = items;
    true
}

fn in_range(body: moddedmc_api::abi::EntityBody, block: [i32; 3]) -> bool {
    // The source queries intersecting player bounding boxes, not feet positions.
    (0..3).all(|axis| {
        let b = f64::from(block[axis]);
        body.max[axis] > b - 3.0 && body.min[axis] < b + 4.0
    })
}

pub(super) fn tick_placed(world: World<'_>, now: u64) {
    let Some(host) = HOST.get() else { return };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let players = host.entities.players(world);
    if players.is_empty() {
        return;
    }
    let Ok(mut next) = NEXT.lock() else { return };
    next.retain(|(w, _, _), due| *w != world.id() || *due > now);
    let Ok(lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(cached) = read_shared(world) else {
        return;
    };
    let has_due = cached.placed.iter().any(|(&id, placement)| {
        let Some((_, tier)) = single_bag(&placement.stack) else {
            return false;
        };
        if placement.dimension != dimension
            || cached.canonical(id) != id
            || !no_foreign_carrier(world, None, id)
        {
            return false;
        }
        let members = inception::placed_passive_members(&cached, id, tier, |child| {
            no_foreign_carrier(world, None, child)
        });
        inception::upgrade_bags(&members)
            .into_iter()
            .any(|upgrade| {
                cached.bags.get(&upgrade).is_some_and(|bag| {
                    installed(bag)
                        .iter()
                        .any(|&(slot, _)| !next.contains_key(&(world.id(), upgrade, slot)))
                })
            })
    });
    if !has_due {
        return;
    }
    let Some(&key) = KEY.get() else { return };
    let Some(Some(mut image)) = host.transfers.read(world, key) else {
        return;
    };
    let Some(mut store) = STORE_CACHE
        .lock()
        .ok()
        .and_then(|cache| {
            cache
                .get(&world.id())
                .filter(|entry| entry.bytes == image)
                .map(|entry| entry.store.as_ref().clone())
        })
        .or_else(|| Store::decode(&image))
    else {
        return;
    };
    // A viewer can be inside a managed menu callback when the world ticks.
    // The guarded native consume rechecks the source and archive together.
    drop(lock);
    let candidates: Vec<_> = store
        .placed
        .iter()
        .filter_map(|(&id, placement)| {
            let (_, tier) = single_bag(&placement.stack)?;
            (placement.dimension == dimension && store.canonical(id) == id).then_some((
                id,
                tier,
                placement.position,
            ))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    for (id, tier, position) in candidates {
        if !no_foreign_carrier(world, None, id) {
            continue;
        }
        let members = inception::placed_passive_members(&store, id, tier, |child| {
            no_foreign_carrier(world, None, child)
        });
        let due_bags: Vec<_> = inception::upgrade_bags(&members)
            .filter_map(|upgrade| {
                let bag = store.bags.get(&upgrade)?;
                let due: Vec<_> = installed(bag)
                    .into_iter()
                    .filter(|&(slot, _)| !next.contains_key(&(world.id(), upgrade, slot)))
                    .collect();
                (!due.is_empty()).then_some((upgrade, due))
            })
            .collect();
        if due_bags.is_empty() {
            continue;
        }
        let Some(observed) =
            placed_transfer::live_carrier_snapshot(world, &store, id, tier, position)
        else {
            continue;
        };
        let [x, y, z] = position;
        let source = Pos { x, y, z };
        for (upgrade, settings) in due_bags {
            let sources =
                inception::ordered(&store, upgrade, &members, inception::inventories_enabled());
            for (slot, filter) in settings {
                let key = (world.id(), upgrade, slot);
                if next.contains_key(&key) {
                    continue;
                }
                let mut hungry = false;
                for &player in &players {
                    if host.entities.with_entity(world, player, |entity| {
                        entity.as_player().is_some()
                            && entity.body().is_some_and(|body| in_range(body, position))
                            && feed(
                                world,
                                entity,
                                (id, upgrade, &sources),
                                &mut store,
                                &filter,
                                &mut image,
                                Some((source, &observed)),
                            )
                    }) == Some(true)
                    {
                        hungry = true;
                        break;
                    }
                }
                next.insert(key, now.saturating_add(if hungry { 10 } else { 100 }));
            }
        }
    }
}
