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
    if closed_root(host, entity, id) != Some(true) {
        return;
    }
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(mut store) = read(world) else { return };
    if store.root_lockout(id, tier).is_some()
        || !store.idle_upgrade_root(id)
        || !no_foreign_carrier(world, Some(entity.id()), id)
    {
        return;
    }
    let Some(snapshot) = host.transfers.snapshot(entity) else {
        return;
    };
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return;
    }
    let members = inception::held_members(&store, id, &snapshot);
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
            let hungry = feed(world, entity, &sources, &mut store, &filter);
            next.insert(key, now.saturating_add(if hungry { 10 } else { 100 }));
        }
    }
}

// Caller owns STORE_LOCK and has validated the carrier and archive.
fn feed(
    world: World<'_>,
    entity: Entity<'_>,
    sources: &[u64],
    store: &mut Store,
    filter: &filters::Filter,
) -> bool {
    let Some(host) = HOST.get() else { return false };
    let (Ok(inspection), Ok(finish)) = (
        moddedmc_api::stacks::require_inspection(),
        interaction::require_consumable_finish(),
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
    let durable = interaction::require_durable_consumable().ok();
    let creative = host.mobs.game_mode(entity) == Some(1);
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
                let bag = store.bags.get(&id)?;
                let consumed = processing::with_amount(bag.items.get(slot)?.as_deref()?, 1)?;
                if let Some(finish) = durable
                    && let Some(use_item) = finish.describe(&consumed)
                    && (creative || bag.infinity() == 0)
                {
                    let key = *KEY.get()?;
                    let before = host.transfers.read(world, key)??;
                    let mut next = store.clone();
                    let after = if creative {
                        before.clone()
                    } else {
                        let trial = next.bags.get_mut(&id)?;
                        trial.items[slot] = remaining.clone();
                        if use_item.remainder.is_empty()
                            || processing::insert(&mut trial.items, &use_item.remainder, |raw| {
                                host.stacks.info(raw).map(|info| info.max_count)
                            })
                            .is_some()
                        {
                            next.encode()?
                        } else {
                            // Overflow still follows the native live remainder path below.
                            Vec::new()
                        }
                    };
                    if !after.is_empty() {
                        let applied = finish.finish(
                            world,
                            entity,
                            &consumed,
                            creative,
                            moddedmc_api::block_output::ArchiveEdit {
                                key,
                                expected: Some(&before),
                                replacement: &after,
                            },
                        );
                        if applied {
                            *store = next;
                        }
                        return Some(applied);
                    }
                }
                if let Ok(archive) = interaction::require_food_archive() {
                    let key = *KEY.get()?;
                    let expected = host.saved.read(&world, key)?;
                    let original = store.bags.get(&id)?.items.clone();
                    let revision = store.food_revision;
                    let next_revision = revision.checked_add(1)?;
                    let result = archive.finish(world, entity, &consumed, key, &expected, |rest| {
                        let bag = store.bags.get_mut(&id)?;
                        bag.items[slot].clone_from(&remaining);
                        let give = !rest.is_empty() && !insert_remainder(bag, rest, host.stacks);
                        store.food_revision = next_revision;
                        Some((store.encode()?, give))
                    });
                    if result == FoodArchiveResult::Applied {
                        return Some(true);
                    }
                    store.bags.get_mut(&id)?.items = original;
                    store.food_revision = revision;
                    match result {
                        FoodArchiveResult::Rejected => return Some(false),
                        FoodArchiveResult::SaveFailed => return None,
                        FoodArchiveResult::Unsupported => (),
                        FoodArchiveResult::Applied => return Some(true),
                    }
                }
                let stack = &mut store.bags.get_mut(&id)?.items[slot];
                let original = std::mem::replace(stack, remaining);
                // Native effects outside the food checkpoint still use the
                // legacy path, which commits the exact debit before use.
                if !write(world, store) {
                    store.bags.get_mut(&id)?.items[slot] = original;
                    return None;
                }
                if let Some(remainder) = finish.finish(entity, &consumed) {
                    if !remainder.is_empty() {
                        place_remainder(world, entity, store, id, &remainder, host.stacks);
                    }
                    return Some(true);
                }
                store.bags.get_mut(&id)?.items[slot] = original;
                if !write(world, store) {
                    moddedmc_api::error("Feeding upgrade could not restore rejected food debit");
                    return None;
                }
                Some(false)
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

fn place_remainder(
    world: World<'_>,
    entity: Entity<'_>,
    store: &mut Store,
    id: u64,
    remainder: &[u8],
    stacks: moddedmc_api::stacks::ItemStacks,
) {
    if let Some(bag) = store.bags.get_mut(&id) {
        let previous = bag.items.clone();
        if insert_remainder(bag, remainder, stacks) {
            if write(world, store) {
                return;
            }
            if let Some(bag) = store.bags.get_mut(&id) {
                bag.items = previous;
            }
        }
    }
    if !interaction::require().is_ok_and(|interaction| interaction.give(entity, remainder)) {
        moddedmc_api::error("Feeding upgrade could not deliver consumed item remainder");
    }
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
                            && feed(world, entity, &sources, &mut store, &filter)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str, count: i32) -> Stack {
        fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(id.into())),
            ("count", Value::Int(count)),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:custom_name".into(),
                    Value::String("named".into()),
                )])),
            ),
        ]))
        .ok()
    }

    #[test]
    fn selects_first_eligible_food_and_debits_exactly_one_without_mutating_input() {
        let items = vec![
            stack("minecraft:stone", 1),
            stack("minecraft:bread", 3),
            stack("minecraft:apple", 1),
        ];
        let inspect = |raw: &[u8]| {
            assert_eq!(stack_count(raw), Some(1));
            (item_id(raw).as_deref() != Some("minecraft:stone")).then_some(FoodInfo {
                nutrition: 5,
                saturation: 6.0,
                always_edible: false,
            })
        };
        assert!(candidate(&items, 19, 20., 20., Default::default(), inspect).is_none());
        let (slot, _, remaining) =
            candidate(&items, 18, 20., 20., Default::default(), inspect).unwrap();
        assert_eq!(slot, 1);
        assert_eq!(
            stack_fields(remaining.as_deref().unwrap()),
            stack_fields(stack("minecraft:bread", 2).as_deref().unwrap())
        );
        assert_eq!(stack_count(items[1].as_deref().unwrap()), Some(3));
        assert!(
            candidate(&items[2..], 18, 20., 20., Default::default(), inspect)
                .unwrap()
                .2
                .is_none()
        );
    }

    #[test]
    fn rejected_food_advances_through_slots_and_sources_until_success_or_write_failure() {
        let mut store = Store::default();
        let mut first = Bag::new(2);
        first.items[1] = stack("minecraft:bread", 3);
        first.items[3] = stack("minecraft:apple", 2);
        let mut second = Bag::new(2);
        second.items[0] = stack("minecraft:carrot", 2);
        store.bags.insert(1, first);
        store.bags.insert(2, second);
        let select = |bag: &Bag, offset| {
            candidate(
                bag.items.get(offset..)?,
                10,
                20.,
                20.,
                Default::default(),
                |_| {
                    Some(FoodInfo {
                        nutrition: 4,
                        saturation: 2.,
                        always_edible: false,
                    })
                },
            )
        };
        let mut attempts = Vec::new();
        assert!(!try_candidates(
            &mut store,
            &[1, 2],
            select,
            |_, id, slot, _, _| {
                attempts.push((id, slot));
                None
            }
        ));
        assert_eq!(attempts, [(1, 1)]);
        attempts.clear();
        assert!(try_candidates(
            &mut store,
            &[1, 2],
            select,
            |store, id, slot, _, remaining| {
                attempts.push((id, slot));
                if id == 1 {
                    return Some(false);
                }
                store.bags.get_mut(&id).unwrap().items[slot] = remaining;
                Some(true)
            }
        ));
        assert_eq!(attempts, [(1, 1), (1, 3), (2, 0)]);
        assert_eq!(
            stack_count(store.bags[&1].items[1].as_deref().unwrap()),
            Some(3)
        );
        assert_eq!(
            stack_count(store.bags[&1].items[3].as_deref().unwrap()),
            Some(2)
        );
        assert_eq!(
            stack_count(store.bags[&2].items[0].as_deref().unwrap()),
            Some(1)
        );
    }

    #[test]
    fn feeding_from_infinity_children_preserves_exact_seeds() {
        for upgrade in [
            "sophisticatedbackpacks:infinity_upgrade",
            "sophisticatedbackpacks:survival_infinity_upgrade",
        ] {
            let mut store = Store::default();
            store.bags.insert(1, Bag::new(2));
            let mut child = Bag::new(2);
            child.upgrades[0] = stack(upgrade, 1);
            child.items[0] = stack("minecraft:bread", 1);
            let seed = child.items[0].clone().unwrap();
            store.bags.insert(2, child);

            for _ in 0..2 {
                assert!(try_candidates(
                    &mut store,
                    &[1, 2],
                    |bag, offset| candidate(
                        bag.items.get(offset..)?,
                        10,
                        20.,
                        20.,
                        Default::default(),
                        |_| Some(FoodInfo {
                            nutrition: 5,
                            saturation: 6.,
                            always_edible: false,
                        }),
                    ),
                    |store, id, slot, _, remaining| {
                        assert_eq!((id, slot), (2, 0));
                        store.bags.get_mut(&id).unwrap().items[slot] = remaining;
                        Some(true)
                    }
                ));
                assert_eq!(
                    stack_fields(store.bags[&2].items[0].as_deref().unwrap()),
                    stack_fields(&seed)
                );
            }
        }
    }

    #[test]
    fn both_tiers_have_independent_settings() {
        let mut bag = Bag::new(2);
        assert!(installed(&bag).is_empty());
        bag.upgrades[0] = stack("sophisticatedbackpacks:feeding_upgrade", 1);
        let advanced = stack("sophisticatedbackpacks:advanced_feeding_upgrade", 1).unwrap();
        let mut filter = filters::Filter::read(&advanced).unwrap();
        filter.feeding.level = player_upgrades::HungerLevel::Full;
        bag.upgrades[1] = filter.write(&advanced);
        let settings = installed(&bag);
        assert_eq!(settings.len(), 2);
        assert_eq!(settings[0].1.templates.len(), 9);
        assert_eq!(settings[0].1.feeding, Default::default());
        assert_eq!(settings[1].1.templates.len(), 16);
        assert_eq!(settings[1].1.feeding, filter.feeding);
    }

    struct Native;
    impl filters::Native for Native {
        fn components(&self, _: &[u8], _: &[u8], _: bool, _: bool) -> Option<bool> {
            Some(true)
        }
        fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
            Some(false)
        }
    }

    #[test]
    fn advanced_food_allow_and_deny_lists_survive_save() {
        let upgrade = stack("sophisticatedbackpacks:advanced_feeding_upgrade", 1).unwrap();
        let bread = stack("minecraft:bread", 3).unwrap();
        let apple = stack("minecraft:apple", 1).unwrap();
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        assert!(filter.set_template(15, Some(&bread)));
        for allow in [true, false] {
            filter.allow = allow;
            let saved = filters::Filter::read(&filter.write(&upgrade).unwrap()).unwrap();
            let matches =
                |raw: &[u8]| saved.matches(raw, &[], &settings::Settings::default(), &Native);
            assert_eq!(matches(&bread), Some(allow));
            assert_eq!(matches(&apple), Some(!allow));
        }
    }

    #[test]
    fn advanced_hunger_modes_and_health_override_drive_candidate_selection() {
        use player_upgrades::HungerLevel;
        let upgrade = stack("sophisticatedbackpacks:advanced_feeding_upgrade", 1).unwrap();
        let items = [stack("minecraft:bread", 2)];
        let inspect = |_: &[u8]| {
            Some(FoodInfo {
                nutrition: 5,
                saturation: 6.0,
                always_edible: false,
            })
        };
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        for (level, minimum) in [
            (HungerLevel::Any, 1),
            (HungerLevel::Half, 2),
            (HungerLevel::Full, 5),
        ] {
            filter.feeding.level = level;
            filter.feeding.immediate_when_hurt = false;
            let saved = filters::Filter::read(&filter.write(&upgrade).unwrap()).unwrap();
            assert!(candidate(&items, 20 - minimum, 20., 20., saved.feeding, inspect).is_some());
            assert!(candidate(&items, 21 - minimum, 20., 20., saved.feeding, inspect).is_none());
        }
        for immediate in [false, true] {
            filter.feeding.immediate_when_hurt = immediate;
            let saved = filters::Filter::read(&filter.write(&upgrade).unwrap()).unwrap();
            assert_eq!(
                candidate(&items, 19, 19.8, 20., saved.feeding, inspect).is_some(),
                immediate
            );
            assert!(candidate(&items, 19, 19.95, 20., saved.feeding, inspect).is_none());
            assert!(candidate(&items, 20, 1., 20., saved.feeding, inspect).is_none());
        }
    }

    #[test]
    fn ominous_bottle_food_requires_the_hurt_override() {
        let items = [stack("minecraft:ominous_bottle", 2)];
        let inspect = |_: &[u8]| {
            Some(FoodInfo {
                nutrition: 4,
                saturation: 2.,
                always_edible: false,
            })
        };
        let policy = player_upgrades::Feeding {
            level: player_upgrades::HungerLevel::Any,
            immediate_when_hurt: true,
        };
        assert!(candidate(&items, 10, 20., 20., policy, inspect).is_none());
        let (_, _, remaining) = candidate(&items, 19, 19., 20., policy, inspect).unwrap();
        assert_eq!(stack_count(remaining.as_deref().unwrap()), Some(1));
        assert!(candidate(&items, 20, 19., 20., policy, inspect).is_none());
        let disabled = player_upgrades::Feeding {
            immediate_when_hurt: false,
            ..policy
        };
        assert!(candidate(&items, 10, 19., 20., disabled, inspect).is_none());
    }

    #[test]
    fn placed_range_is_a_three_block_expansion_of_the_block() {
        let body = |min, max| moddedmc_api::abi::EntityBody {
            min,
            max,
            ..Default::default()
        };
        // Feet outside the range, but part of the player intersects it.
        assert!(in_range(body([-3.5, 0., 0.], [-2.9, 1.8, 0.6]), [0; 3]));
        assert!(in_range(body([0., -4., 0.], [0.6, -2.2, 0.6]), [0; 3]));
        // Touching the boundary without overlap is not an intersection.
        assert!(!in_range(body([-3.6, 0., 0.], [-3., 1.8, 0.6]), [0; 3]));
        assert!(!in_range(body([0., 4., 0.], [0.6, 5.8, 0.6]), [0; 3]));
        assert!(!in_range(body([0., 0., 4.1], [0.6, 1.8, 4.7]), [0; 3]));
    }
}
