//! Basic feeding: use the release's default hunger policy and retry intervals.
use super::*;
use moddedmc_api::stacks::{FoodInfo, StacksExtension};

const ID: &str = "sophisticatedbackpacks:feeding_upgrade";
static NEXT: LazyLock<Mutex<HashMap<(usize, u64), u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn candidate(
    items: &[Stack],
    hunger: u8,
    health: f32,
    max_health: f32,
    inspect: impl Fn(&[u8]) -> Option<FoodInfo>,
) -> Option<(usize, FoodInfo, Stack)> {
    items.iter().enumerate().find_map(|(slot, stack)| {
        let raw = stack.as_deref()?;
        let id = item_id(raw)?;
        if id == "minecraft:ominous_bottle" {
            return None;
        }
        let mut fields = stack_fields(raw)?;
        let count = stack_count(raw)?;
        fields.insert("count".into(), Value::Int(1));
        let single = fastnbt::to_bytes(&fields).ok()?;
        let food = inspect(&single)?;
        if !(1..=255).contains(&food.nutrition)
            || !food.saturation.is_finite()
            || food.saturation < 0.0
            || !player_upgrades::Feeding::default().admits(&id, food, hunger, health, max_health)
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

fn plain_consumable(stacks: moddedmc_api::stacks::ItemStacks, raw: &[u8]) -> bool {
    // shortcut: needs host native finish-consuming a stack (effects, use
    // remainder, item-specific behavior and statistics). Do not destroy food
    // whose native effects/remainder cannot be delivered by PlayerFood::eat.
    if !processing::safe_stack(raw)
        || stacks.component(raw, "minecraft:use_remainder").is_some()
        || stacks
            .component(raw, "minecraft:suspicious_stew_effects")
            .is_some()
    {
        return false;
    }
    let Some(data) = stacks.component(raw, "minecraft:consumable") else {
        return false;
    };
    let Ok(root) = fastnbt::from_bytes::<HashMap<String, Value>>(&data) else {
        return false;
    };
    let Some(Value::Compound(component)) = root.get("value") else {
        return false;
    };
    matches!(
        component.get("on_consume_effects"),
        None | Some(Value::List(_))
    ) && !matches!(component.get("on_consume_effects"), Some(Value::List(effects)) if !effects.is_empty())
}

fn installed(bag: &Bag) -> bool {
    bag.infinity() == 0
        && bag
            .upgrades
            .iter()
            .flatten()
            .any(|raw| single_item_id(raw).as_deref() == Some(ID))
}

pub(super) fn tick(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8, now: u64) {
    let Some(host) = HOST.get() else { return };
    let Ok(mut next) = NEXT.lock() else { return };
    next.retain(|(w, _), due| *w != world.id() || *due > now);
    if closed_root(host, entity, id) != Some(true) {
        return;
    }
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    if ACTIVE
        .lock()
        .map_or(true, |active| active.contains_key(&id))
    {
        return;
    }
    let Some(mut store) = read(world) else { return };
    if store.root_lockout(id, tier).is_some() || store.group_view(id, tier).is_some() {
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
        let key = (world.id(), upgrade);
        if next.contains_key(&key) || !store.bags.get(&upgrade).is_some_and(installed) {
            continue;
        }
        let sources =
            inception::ordered(&store, upgrade, &members, inception::inventories_enabled());
        let hungry = feed(world, entity, &sources, &mut store);
        next.insert(key, now.saturating_add(if hungry { 10 } else { 100 }));
    }
}

// Caller owns STORE_LOCK and has validated the carrier and archive.
fn feed(world: World<'_>, entity: Entity<'_>, sources: &[u64], store: &mut Store) -> bool {
    let Some(host) = HOST.get() else { return false };
    let (Ok(inspection), Ok(eat)) = (
        moddedmc_api::stacks::require_inspection(),
        interaction::require_player_food(),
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
    let mut consumed = false;
    if health > 0.0
        && host.mobs.game_mode(entity).is_some_and(|mode| mode != 3)
        && let Some((id, (slot, food, remaining))) = sources.iter().find_map(|&id| {
            let bag = store.bags.get(&id)?;
            if bag.infinity() != 0 {
                return None;
            }
            candidate(&bag.items, hunger.food, health, max_health, |raw| {
                plain_consumable(host.stacks, raw)
                    .then(|| inspection.food(raw))
                    .flatten()
            })
            .map(|candidate| (id, candidate))
        })
    {
        let original =
            std::mem::replace(&mut store.bags.get_mut(&id).unwrap().items[slot], remaining);
        // shortcut: needs host food compare-and-commit transaction for crash
        // atomicity. Commit the debit first; never grant food on a failed write.
        // Native rejection restores the exact stack while the store is locked.
        if write(world, store) {
            consumed = eat.eat(
                entity,
                food.nutrition as u8,
                food.saturation / (2.0 * food.nutrition as f32),
                food.always_edible,
                None,
            );
            if !consumed {
                if let Some(bag) = store.bags.get_mut(&id) {
                    bag.items[slot] = original;
                }
                if !write(world, store) {
                    moddedmc_api::error("Feeding upgrade could not restore rejected food debit");
                }
            }
        } else if let Some(bag) = store.bags.get_mut(&id) {
            bag.items[slot] = original;
        }
    }
    let after = inspection
        .hunger(entity)
        .map_or(hunger.food, |value| value.food);
    player_upgrades::feeding_cooldown(consumed, after) == 10
}

fn in_range(position: moddedmc_api::Position, block: [i32; 3]) -> bool {
    [position.x, position.y, position.z]
        .into_iter()
        .zip(block)
        .all(|(p, b)| p >= f64::from(b) - 3.0 && p <= f64::from(b) + 4.0)
}

pub(super) fn tick_placed(world: World<'_>, now: u64) {
    let Some(host) = HOST.get() else { return };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(mut next) = NEXT.lock() else { return };
    next.retain(|(w, _), due| *w != world.id() || *due > now);
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(mut store) = read(world) else { return };
    let candidates: Vec<_> = store
        .placed
        .iter()
        .filter_map(|(&id, placement)| {
            let (_, tier) = single_bag(&placement.stack)?;
            (placement.dimension == dimension && store.group_view(id, tier).is_none())
                .then_some((id, placement.position))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    let players = host.entities.players(world);
    for (id, position) in candidates {
        if ACTIVE.lock().map_or(true, |views| views.contains_key(&id)) {
            continue;
        }
        let [x, y, z] = position;
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[moddedmc_api::abi::Pos { x, y, z }], &mut state)
            || state[0] == content::UNLOADED_STATE
        {
            continue;
        }
        let members = inception::members(&store, id);
        for upgrade in inception::upgrade_bags(&members) {
            let key = (world.id(), upgrade);
            if next.contains_key(&key) || !store.bags.get(&upgrade).is_some_and(installed) {
                continue;
            }
            let sources =
                inception::ordered(&store, upgrade, &members, inception::inventories_enabled());
            let mut hungry = false;
            for &player in &players {
                if host.entities.with_entity(world, player, |entity| {
                    entity
                        .as_player()
                        .is_some_and(|p| in_range(p.position(), position))
                        && feed(world, entity, &sources, &mut store)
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
        assert!(candidate(&items, 19, 20., 20., inspect).is_none());
        let (slot, _, remaining) = candidate(&items, 18, 20., 20., inspect).unwrap();
        assert_eq!(slot, 1);
        assert_eq!(
            stack_fields(remaining.as_deref().unwrap()),
            stack_fields(stack("minecraft:bread", 2).as_deref().unwrap())
        );
        assert_eq!(stack_count(items[1].as_deref().unwrap()), Some(3));
        assert!(
            candidate(&items[2..], 18, 20., 20., inspect)
                .unwrap()
                .2
                .is_none()
        );
    }

    #[test]
    fn basic_only() {
        let mut bag = Bag::new(0);
        assert!(!installed(&bag));
        bag.upgrades[0] = stack("sophisticatedbackpacks:advanced_feeding_upgrade", 1);
        assert!(!installed(&bag));
        bag.upgrades[0] = stack(ID, 1);
        assert!(installed(&bag));
    }

    #[test]
    fn placed_range_is_a_three_block_expansion_of_the_block() {
        let pos = |x, y, z| moddedmc_api::Position {
            x,
            y,
            z,
            ..Default::default()
        };
        assert!(in_range(pos(-3., 4., 4.), [0, 0, 0]));
        assert!(!in_range(pos(-3.01, 0., 0.), [0, 0, 0]));
        assert!(!in_range(pos(0., 4.01, 0.), [0, 0, 0]));
    }
}
