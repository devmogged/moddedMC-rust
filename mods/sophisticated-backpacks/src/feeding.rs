//! Feeding upgrades: persistent food filters, hunger policy and retry intervals.
use super::*;
use moddedmc_api::interaction::FoodArchiveResult;
use moddedmc_api::stacks::{FoodInfo, StacksExtension};

type Schedule = HashMap<(usize, u64, usize), u64>;
static NEXT: LazyLock<Mutex<Schedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn candidate(
    items: &[Stack],
    hunger: u8,
    health: f32,
    max_health: f32,
    policy: player_upgrades::Feeding,
    inspect: impl Fn(&[u8]) -> Option<FoodInfo>,
) -> Option<(usize, FoodInfo, Stack)> {
    items.iter().enumerate().find_map(|(slot, stack)| {
        let raw = stack.as_deref()?;
        let id = item_id(raw)?;
        let mut fields = stack_fields(raw)?;
        let count = stack_count(raw)?;
        fields.insert("count".into(), Value::Int(1));
        let single = fastnbt::to_bytes(&fields).ok()?;
        let food = inspect(&single)?;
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
    let Some(&key) = KEY.get() else { return };
    let Some(Some(mut expected)) = host.transfers.read(world, key) else {
        return;
    };
    let Some(mut store) = Store::decode(&expected) else {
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
    let members = inception::held_members(&store, id, &snapshot);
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
                &sources,
                &mut store,
                &filter,
                Some(&mut expected),
            );
            next.insert(key, now.saturating_add(if hungry { 10 } else { 100 }));
        }
    }
}

// Caller has validated the carrier. An open held bag must supply the exact
// archive image it decoded; placed callers keep the existing STORE_LOCK route.
fn feed(
    world: World<'_>,
    entity: Entity<'_>,
    sources: &[u64],
    store: &mut Store,
    filter: &filters::Filter,
    mut held_image: Option<&mut Vec<u8>>,
) -> bool {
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
                    |raw| {
                        (processing::safe_stack(raw)
                            && host.stacks.component(raw, "minecraft:consumable").is_some()
                            && filter.matches(raw, &bag.items, &bag.settings, &host.stacks)
                                == Some(true))
                        .then(|| inspection.food(raw))
                        .flatten()
                    },
                )
            },
            |store, id, slot, _, remaining| {
                let consumed =
                    processing::with_amount(store.bags.get(&id)?.items[slot].as_deref()?, 1)?;
                let key = *KEY.get()?;
                let placed_image = if held_image.is_none() {
                    Some(host.saved.read(&world, key)?)
                } else {
                    None
                };
                let expected = held_image.as_deref().or(placed_image.as_ref())?;
                let mut updated_image = None;
                let original = store.bags.get(&id)?.items.clone();
                let revision = store.transfer_revision;
                let next_revision = revision.checked_add(1)?;
                let result = archive.finish(world, entity, &consumed, key, expected, |rest| {
                    let bag = store.bags.get_mut(&id)?;
                    bag.items[slot].clone_from(&remaining);
                    let give = !rest.is_empty() && !insert_remainder(bag, rest, host.stacks);
                    store.transfer_revision = next_revision;
                    let after = store.encode()?;
                    if placed_image.is_none() {
                        updated_image = Some(after.clone());
                    }
                    Some((after, give))
                });
                if result == FoodArchiveResult::Applied {
                    if let (Some(image), Some(after)) = (held_image.as_deref_mut(), updated_image) {
                        *image = after;
                        queue_cargo_refresh(world, store, id);
                    }
                    return Some(true);
                }
                store.bags.get_mut(&id)?.items = original;
                store.transfer_revision = revision;
                (result != FoodArchiveResult::SaveFailed
                    && (placed_image.is_some()
                        || host.saved.read(&world, key).as_ref() == Some(expected)))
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
    let Ok(mut next) = NEXT.lock() else { return };
    next.retain(|(w, _, _), due| *w != world.id() || *due > now);
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(mut store) = read(world) else { return };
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
    let players = host.entities.players(world);
    for (id, tier, position) in candidates {
        if !store.idle_upgrade_root(id)
            || !no_foreign_carrier(world, None, id)
            || placed_transfer::live_carrier_snapshot(world, &store, id, tier, position).is_none()
        {
            continue;
        }
        let members = inception::members(&store, id);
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
                let mut hungry = false;
                for &player in &players {
                    if host.entities.with_entity(world, player, |entity| {
                        entity.as_player().is_some()
                            && entity.body().is_some_and(|body| in_range(body, position))
                            && feed(world, entity, &sources, &mut store, &filter, None)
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
