//! Basic alchemy: select a useful drinkable potion and return its empty bottle.
use super::*;
use moddedmc_api::stacks::PotionEffect;
use player_upgrades::{Condition, LivingState, PotionMatch};

const ID: &str = "sophisticatedbackpacks:alchemy_upgrade";
const DRINK_TICKS: u64 = 32;
const CHECK_INTERVAL: u64 = 5;

#[derive(Clone, Copy)]
enum Carrier {
    Held(Owner),
    Placed([i32; 3]),
}

struct Drink {
    carrier: Carrier,
    root: u64,
    tier: u8,
    source: u64,
    target: i32,
    uuid: [u8; 16],
    slot: usize,
    original: Vec<u8>,
    effects: Vec<PotionEffect>,
}

enum Schedule {
    Drinking { due: u64, drink: Drink },
    Cooldown(u64),
}
type Schedules = HashMap<(usize, u64), Schedule>;
static SCHEDULE: LazyLock<Mutex<Schedules>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn installed(bag: &Bag) -> bool {
    bag.infinity() == 0
        && bag
            .upgrades
            .iter()
            .flatten()
            .any(|raw| single_item_id(raw).as_deref() == Some(ID))
}

// Without an alchemy filter editor, only automatically select beneficial
// vanilla effects. In particular, never auto-drink poison or harming.
fn beneficial(id: &str) -> bool {
    matches!(
        id,
        "minecraft:instant_health"
            | "minecraft:regeneration"
            | "minecraft:fire_resistance"
            | "minecraft:water_breathing"
            | "minecraft:speed"
            | "minecraft:haste"
            | "minecraft:slow_falling"
            | "minecraft:strength"
            | "minecraft:night_vision"
            | "minecraft:invisibility"
            | "minecraft:jump_boost"
            | "minecraft:luck"
            | "minecraft:resistance"
    )
}

fn ordinary_potion(raw: &[u8]) -> bool {
    if item_id(raw).as_deref() != Some("minecraft:potion") || !processing::safe_stack(raw) {
        return false;
    }
    // shortcut: needs host native finish-consuming a stack (custom use
    // duration, remainder, duration scale, effect flags and consume effects).
    // Base vanilla potions all have a 32-tick use time and one glass bottle.
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    match fields.get("components") {
        Some(Value::Compound(components)) => components.iter().all(|(key, value)| {
            key == "minecraft:potion_contents"
                && matches!(value, Value::Compound(contents) if !contents.contains_key("custom_effects"))
        }),
        None => true,
        _ => false,
    }
}

fn useful(state: LivingState, offered: &[PotionEffect], active: &[PotionEffect]) -> bool {
    let Some(first) = offered.first() else {
        return false;
    };
    let condition = Condition::for_effect(&first.id);
    offered
        .iter()
        .all(|e| beneficial(&e.id) && (e.duration > 0 || e.duration == -1))
        && condition.matches(state, condition.default_value())
        && PotionMatch::default().should_apply(offered, active)
}

fn living_state(host: &Host, entity: Entity<'_>) -> Option<LivingState> {
    let (health, max_health) = host.mobs.health(entity)?;
    if !health.is_finite()
        || health <= 0.0
        || !max_health.is_finite()
        || max_health <= 0.0
        || entity.as_player().is_some() && host.mobs.game_mode(entity)? == 3
    {
        return None;
    }
    Some(LivingState {
        health,
        max_health,
        underwater: entity.water_contact().is_some_and(|(_, eyes, _)| eyes),
        fall_distance: host.effects.fall_distance(entity).unwrap_or_default(),
        // shortcut: needs host read of native isOnFire, isSprinting and
        // server player isDestroyingBlock. Never guess these from motion or lava.
        ..Default::default()
    })
}

fn active_effects(
    host: &Host,
    entity: Entity<'_>,
    offered: &[PotionEffect],
) -> Option<Vec<PotionEffect>> {
    let mut active = Vec::new();
    for effect in offered {
        if host.effects.has_effect(entity, &effect.id)? {
            let instance = host.effects.effect_instance(entity, &effect.id)?;
            active.push(PotionEffect {
                id: effect.id.clone(),
                duration: instance.duration,
                amplifier: instance.amplifier,
            });
        }
    }
    Some(active)
}

fn exchange(bag: &Bag, slot: usize, native: &impl filters::Native) -> Option<Bag> {
    let bottle = marker("minecraft:glass_bottle")?;
    // The existing one-item exchange planner debits exactly one and inserts
    // the remainder with the bag's stack limits, without allowing voiding.
    transfers::tool_swap_plan(bag, slot, &bottle, 64, native).map(|(trial, _)| trial)
}

fn select(
    host: &Host,
    entity: Entity<'_>,
    bag: &Bag,
    root: (u64, u8),
    source: u64,
    carrier: Carrier,
) -> Option<Drink> {
    if bag.infinity() != 0 {
        return None;
    }
    let state = living_state(host, entity)?;
    let inspect = moddedmc_api::stacks::require_inspection().ok()?;
    let uuid = host.mobs.uuid(entity)?;
    for (slot, raw) in bag
        .items
        .iter()
        .enumerate()
        .filter_map(|(slot, raw)| Some((slot, raw.as_ref()?)))
    {
        if !ordinary_potion(raw) {
            continue;
        }
        let mut one = stack_fields(raw)?;
        one.insert("count".into(), Value::Int(1));
        let one = fastnbt::to_bytes(&one).ok()?;
        let Some(effects) = inspect.potion_effects(&one) else {
            continue;
        };
        // shortcut: needs host native instant effect application for undead
        // and other entities with inverted healing; only heal players directly.
        if entity.as_player().is_none()
            && effects.iter().any(|e| e.id == "minecraft:instant_health")
        {
            continue;
        }
        let Some(active) = active_effects(host, entity, &effects) else {
            continue;
        };
        if useful(state, &effects, &active) && exchange(bag, slot, &host.stacks).is_some() {
            return Some(Drink {
                carrier,
                root: root.0,
                tier: root.1,
                source,
                target: entity.id(),
                uuid,
                slot,
                original: raw.clone(),
                effects,
            });
        }
    }
    None
}

fn ready(key: (usize, u64), now: u64) -> bool {
    SCHEDULE.lock().is_ok_and(|mut entries| {
        if matches!(entries.get(&key), Some(Schedule::Cooldown(due)) if *due <= now) {
            entries.remove(&key);
        }
        !entries.contains_key(&key)
    })
}

fn schedule(key: (usize, u64), now: u64, drink: Option<Drink>) {
    if let Ok(mut entries) = SCHEDULE.lock() {
        entries.insert(
            key,
            match drink {
                Some(drink) => Schedule::Drinking {
                    due: now.saturating_add(DRINK_TICKS),
                    drink,
                },
                None => Schedule::Cooldown(now.saturating_add(CHECK_INTERVAL)),
            },
        );
    }
}

fn select_route(
    host: &Host,
    entity: Entity<'_>,
    store: &Store,
    root: (u64, u8),
    sources: &[u64],
    carrier: Carrier,
) -> Option<Drink> {
    sources.iter().find_map(|&source| {
        select(
            host,
            entity,
            store.bags.get(&source)?,
            root,
            source,
            carrier,
        )
    })
}

pub(super) fn tick(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8, now: u64) {
    let Some(host) = HOST.get() else { return };
    if closed_root(host, entity, id) != Some(true) {
        return;
    }
    let Some(owner) = Owner::capture(entity) else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    if ACTIVE.lock().map_or(true, |views| views.contains_key(&id)) {
        return;
    }
    let Some(store) = read(world) else { return };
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
        if !ready(key, now) || !store.bags.get(&upgrade).is_some_and(installed) {
            continue;
        }
        let sources =
            inception::ordered(&store, upgrade, &members, inception::inventories_enabled());
        schedule(
            key,
            now,
            select_route(
                host,
                entity,
                &store,
                (id, tier),
                &sources,
                Carrier::Held(owner),
            ),
        );
    }
}

fn loaded(world: World<'_>, position: [i32; 3]) -> bool {
    let [x, y, z] = position;
    let mut state = [content::UNLOADED_STATE];
    world.read(&[moddedmc_api::abi::Pos { x, y, z }], &mut state)
        && state[0] != content::UNLOADED_STATE
}

fn bounds(position: [i32; 3]) -> ([f64; 3], [f64; 3]) {
    (
        position.map(|p| f64::from(p) - 3.0),
        position.map(|p| f64::from(p) + 4.0),
    )
}

pub(super) fn tick_placed(world: World<'_>, now: u64) {
    let Some(host) = HOST.get() else { return };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.try_lock() else {
        return;
    };
    let Some(store) = read(world) else { return };
    for (&id, placement) in &store.placed {
        if placement.dimension != dimension
            || ACTIVE.lock().map_or(true, |views| views.contains_key(&id))
        {
            continue;
        }
        let Some((_, tier)) = single_bag(&placement.stack) else {
            continue;
        };
        if store.group_view(id, tier).is_some() || !loaded(world, placement.position) {
            continue;
        }
        let members = inception::members(&store, id);
        let (min, max) = bounds(placement.position);
        for upgrade in inception::upgrade_bags(&members) {
            let key = (world.id(), upgrade);
            if !ready(key, now) || !store.bags.get(&upgrade).is_some_and(installed) {
                continue;
            }
            let sources =
                inception::ordered(&store, upgrade, &members, inception::inventories_enabled());
            let drink = host
                .entities
                .entities_matching(world, min, max, 0, 0)
                .into_iter()
                .find_map(|target| {
                    host.entities
                        .with_entity(world, target, |entity| {
                            select_route(
                                host,
                                entity,
                                &store,
                                (id, tier),
                                &sources,
                                Carrier::Placed(placement.position),
                            )
                        })
                        .flatten()
                });
            schedule(key, now, drink);
        }
    }
}

fn unique_held(world: World<'_>, host: &Host, id: u64) -> bool {
    let mut count = 0;
    for player in host.entities.players(world) {
        count += host
            .entities
            .with_entity(world, player, |entity| {
                (0..=40)
                    .filter(|&slot| {
                        entity
                            .player_inventory_item(slot)
                            .as_deref()
                            .and_then(tier)
                            .is_some()
                            && entity
                                .player_inventory_stack(slot)
                                .as_deref()
                                .and_then(stack_bag)
                                .is_some_and(|(bag, _)| bag == id)
                    })
                    .count()
            })
            .unwrap_or_default();
        if count > 1 {
            return false;
        }
    }
    count == 1
}

fn finish(world: World<'_>, host: &Host, id: u64, drink: Drink) {
    if matches!(drink.carrier, Carrier::Held(_)) && !unique_held(world, host, drink.root) {
        return;
    }
    host.entities.with_entity(world, drink.target, |entity| {
        if host.mobs.uuid(entity) != Some(drink.uuid) || living_state(host, entity).is_none() {
            return;
        }
        if let Carrier::Held(owner) = drink.carrier
            && (!owner.matches(entity)
                || !has_bag(entity, drink.root, drink.tier)
                || closed_root(host, entity, drink.root) != Some(true))
        {
            return;
        }
        let Ok(_lock) = STORE_LOCK.try_lock() else {
            return;
        };
        if ACTIVE
            .lock()
            .map_or(true, |views| views.contains_key(&drink.root))
        {
            return;
        }
        let Some(mut store) = read(world) else { return };
        if store.group_view(drink.root, drink.tier).is_some() {
            return;
        }
        let members = match drink.carrier {
            Carrier::Held(_) => {
                if store.root_lockout(drink.root, drink.tier).is_some() {
                    return;
                }
                let Some(snapshot) = host.transfers.snapshot(entity) else {
                    return;
                };
                if !unique_carrier(snapshot.slots.iter().cloned(), drink.root, drink.tier)
                    || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == drink.root)
                {
                    return;
                }
                inception::held_members(&store, drink.root, &snapshot)
            }
            Carrier::Placed(position) => {
                if !store.placed.get(&drink.root).is_some_and(|p| {
                    p.position == position
                        && world.dimension_id() == Some(p.dimension.as_str())
                        && single_bag(&p.stack) == Some((drink.root, drink.tier))
                }) || !loaded(world, position)
                {
                    return;
                }
                inception::members(&store, drink.root)
            }
        };
        if !inception::upgrade_bags(&members).any(|upgrade| upgrade == id)
            || !store.bags.get(&id).is_some_and(installed)
            || !inception::ordered(&store, id, &members, inception::inventories_enabled())
                .contains(&drink.source)
        {
            return;
        }
        let Some(bag) = store
            .bags
            .get(&drink.source)
            .filter(|bag| bag.infinity() == 0)
        else {
            return;
        };
        if !same_stack(
            &bag.items.get(drink.slot).cloned().unwrap_or_default(),
            &Some(drink.original),
        ) {
            return;
        }
        let Some(trial) = exchange(bag, drink.slot, &host.stacks) else {
            return;
        };
        let Some(original) = store.bags.insert(drink.source, trial) else {
            return;
        };
        // shortcut: needs host atomic compare-and-commit of archive and native
        // consumption. Debit and return bottle together before granting any
        // effects; defer debit until the drink completes to survive unload.
        if !write(world, &store) {
            return;
        }
        let mut applied = false;
        for effect in drink.effects {
            applied |= if effect.id == "minecraft:instant_health" {
                host.mobs.heal(
                    entity,
                    4i32.wrapping_shl(u32::from(effect.amplifier)).max(0) as f32,
                )
            } else {
                entity.add_effect(&effect.id, effect.duration, effect.amplifier, false, true)
            };
        }
        if !applied {
            store.bags.insert(drink.source, original);
            if !write(world, &store) {
                moddedmc_api::error("Alchemy upgrade could not restore rejected potion debit");
            }
        }
    });
}

// Completion runs every tick, independent of the five-tick candidate scan.
pub(super) fn finish_due(world: World<'_>, now: u64) {
    let Some(host) = HOST.get() else { return };
    let due = {
        let Ok(mut entries) = SCHEDULE.lock() else {
            return;
        };
        let keys: Vec<_> = entries
            .iter()
            .filter_map(|(&key, state)| {
                (key.0 == world.id()
                    && matches!(state, Schedule::Drinking { due, .. } if *due <= now))
                .then_some(key)
            })
            .collect();
        entries.retain(|(w, _), state| {
            *w != world.id() || !matches!(state, Schedule::Cooldown(due) if *due <= now)
        });
        keys.into_iter()
            .filter_map(|key| {
                let Schedule::Drinking { drink, .. } =
                    entries.insert(key, Schedule::Cooldown(now.saturating_add(CHECK_INTERVAL)))?
                else {
                    return None;
                };
                Some((key.1, drink))
            })
            .collect::<Vec<_>>()
    };
    for (id, drink) in due {
        finish(world, host, id, drink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn effect(id: &str, amplifier: u8) -> PotionEffect {
        PotionEffect {
            id: format!("minecraft:{id}"),
            duration: 100,
            amplifier,
        }
    }
    #[test]
    fn only_useful_potions_and_missing_or_weaker_effects() {
        let state = LivingState {
            health: 14.9,
            max_health: 20.,
            underwater: true,
            on_fire: true,
            ..Default::default()
        };
        let regen = effect("regeneration", 0);
        assert!(useful(state, std::slice::from_ref(&regen), &[]));
        assert!(!useful(
            state,
            std::slice::from_ref(&regen),
            std::slice::from_ref(&regen)
        ));
        assert!(useful(state, &[effect("regeneration", 1)], &[regen]));
        assert!(useful(state, &[effect("water_breathing", 0)], &[]));
        assert!(useful(state, &[effect("fire_resistance", 0)], &[]));
        assert!(!useful(
            LivingState {
                health: 15.,
                ..state
            },
            &[effect("instant_health", 0)],
            &[]
        ));
        assert!(!useful(
            LivingState::default(),
            &[effect("water_breathing", 0)],
            &[]
        ));
        assert!(!useful(state, &[effect("poison", 0)], &[]));
        assert!(!useful(state, &[], &[]));
    }
    struct Exact;
    impl filters::Native for Exact {
        fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
            Some(same_stack(&Some(a.to_vec()), &Some(b.to_vec())))
        }
        fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
            Some(false)
        }
    }
    #[test]
    fn basic_only_and_bottle_remainder_is_lossless() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker("sophisticatedbackpacks:advanced_alchemy_upgrade");
        assert!(!installed(&bag));
        bag.upgrades[0] = marker(ID);
        assert!(installed(&bag));
        bag.items.fill(marker("minecraft:stone"));
        bag.items[0] = marker("minecraft:potion");
        let trial = exchange(&bag, 0, &Exact).unwrap();
        assert_eq!(
            item_id(trial.items[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:glass_bottle")
        );
        let mut stacked = stack_fields(bag.items[0].as_deref().unwrap()).unwrap();
        stacked.insert("count".into(), Value::Int(2));
        bag.items[0] = fastnbt::to_bytes(&stacked).ok();
        assert!(exchange(&bag, 0, &Exact).is_none());
        bag.items[1] = None;
        let trial = exchange(&bag, 0, &Exact).unwrap();
        assert_eq!(stack_count(trial.items[0].as_deref().unwrap()), Some(1));
        assert_eq!(
            item_id(trial.items[1].as_deref().unwrap()).as_deref(),
            Some("minecraft:glass_bottle")
        );
        assert_eq!(stack_count(bag.items[0].as_deref().unwrap()), Some(2));
    }
    #[test]
    fn drinkable_only() {
        assert!(ordinary_potion(&marker("minecraft:potion").unwrap()));
        assert!(!ordinary_potion(
            &marker("minecraft:splash_potion").unwrap()
        ));
        assert!(!ordinary_potion(
            &marker("minecraft:lingering_potion").unwrap()
        ));
    }
}
