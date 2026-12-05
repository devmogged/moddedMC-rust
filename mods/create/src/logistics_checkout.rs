//! Stock Ticker payment register and guarded shopping list checkout.
//! Inventory changes run on the world tick, outside the copied-hand block
//! callback. The player slots and cash register share one host transaction.
use crate::{
    ENTITIES, STACKS,
    belt_inventory::{count, with_count},
    filtering::{Compound, same_item},
    logistics_network::{self as network, Frequency},
    logistics_shop,
    logistics_stock::{self as stock, Entry},
    processing_recipes::item_id,
};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit, Transactions},
};
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

const REGISTER: &str = "ReceivedPayments";
pub(crate) const CAPACITY: usize = 27;
const MAIN: usize = 36;
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TRANSACTIONS.set(player_transactions::require()?);
    Ok(())
}

type Slots = Vec<Option<Value>>;

fn register(fields: &Compound) -> Option<Slots> {
    let mut slots = vec![None; CAPACITY];
    let Some(value) = fields.get(REGISTER) else {
        return Some(slots);
    };
    let Value::Compound(data) = value else {
        return None;
    };
    if data.get("Size") != Some(&Value::Int(CAPACITY as i32)) {
        return None;
    }
    let Value::List(items) = data.get("Items")? else {
        return None;
    };
    for value in items {
        let Value::Compound(mut item) = value.clone() else {
            return None;
        };
        let Value::Int(slot) = item.remove("Slot")? else {
            return None;
        };
        let entry = slots.get_mut(usize::try_from(slot).ok()?)?;
        let value = Value::Compound(item);
        if entry.is_some() || count(&value) <= 0 || item_id(&value).is_none() {
            return None;
        }
        *entry = Some(value);
    }
    Some(slots)
}

fn save_register(fields: &mut Compound, slots: &[Option<Value>]) -> Option<()> {
    let mut items = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        if let Some(value) = slot {
            let Value::Compound(mut item) = value.clone() else {
                return None;
            };
            item.insert("Slot".into(), Value::Int(index as i32));
            items.push(Value::Compound(item));
        }
    }
    fields.insert(
        REGISTER.into(),
        Value::Compound(HashMap::from([
            ("Size".into(), Value::Int(CAPACITY as i32)),
            ("Items".into(), Value::List(items)),
        ])),
    );
    Some(())
}

fn max_count(value: &Value) -> Option<i32> {
    let bytes = fastnbt::to_bytes(&with_count(value, 1)).ok()?;
    let max = STACKS.get()?.info(&bytes)?.max_count;
    i32::try_from(max).ok().filter(|n| *n > 0)
}

/// Return how much of an actual saved stack fit, merging equal components first.
fn insert(slots: &mut [Option<Value>], item: &Value, max: i32) -> i32 {
    let mut left = count(item);
    for existing in slots.iter_mut().flatten() {
        if same_item(existing, item, true) {
            let n = left.min((max - count(existing)).max(0));
            *existing = with_count(existing, count(existing) + n);
            left -= n;
        }
    }
    for slot in slots.iter_mut().filter(|s| s.is_none()) {
        if left == 0 {
            break;
        }
        let n = left.min(max);
        *slot = Some(with_count(item, n));
        left -= n;
    }
    count(item) - left
}

fn register_replacement(fields: &mut Compound, slots: &[Option<Value>]) -> Option<Vec<u8>> {
    save_register(fields, slots)?;
    let bytes = fastnbt::to_bytes(fields).ok()?;
    (bytes.len() <= 60_000).then_some(bytes)
}

/// The released ticker exposes its payment inventory to automation on every face.
pub(crate) fn receive_batch(world: World<'_>, pos: Pos, item: &Value, simulate: bool) -> i32 {
    let Some((before, mut fields)) = stock::ticker_snapshot(world, pos) else {
        return 0;
    };
    let Some(mut slots) = register(&fields) else {
        return 0;
    };
    let Some(max) = max_count(item).map(|max| max.min(64)) else {
        return 0;
    };
    if count(item) <= 0 || count(item) > max {
        return 0;
    }
    let accepted = insert(&mut slots, item, max);
    if accepted == 0 {
        return 0;
    }
    let Some(bytes) = register_replacement(&mut fields, &slots) else {
        return 0;
    };
    if simulate || world.compare_entity(pos, &before, &bytes) {
        accepted
    } else {
        0
    }
}

pub(crate) fn receive_item(offer: &moddedmc_api::item_input::Offer<'_>) -> u32 {
    let Ok(item) = fastnbt::from_bytes::<Value>(offer.stack) else {
        return 0;
    };
    if count(&item) != 1 {
        return 0;
    }
    receive_batch(offer.world, offer.position, &item, offer.simulate) as u32
}

fn take_one(slot: &mut Option<Value>, expected: Option<&Value>) -> Option<Value> {
    let item = slot.as_ref()?;
    let result = with_count(item, 1);
    if let Some(expected) = expected {
        if expected != &result {
            return None;
        }
        let rest = count(item) - 1;
        *slot = (rest > 0).then(|| with_count(item, rest));
    }
    Some(result)
}

pub(crate) fn extract_item(take: moddedmc_api::item_input::Take<'_>) -> Option<Vec<u8>> {
    let (before, mut fields) = stock::ticker_snapshot(take.world, take.position)?;
    if before.state != take.state {
        return None;
    }
    let mut slots = register(&fields)?;
    let expected = take
        .expected
        .map(fastnbt::from_bytes::<Value>)
        .transpose()
        .ok()?;
    let result = take_one(slots.get_mut(take.slot as usize)?, expected.as_ref())?;
    let bytes = fastnbt::to_bytes(&result).ok()?;
    if expected.is_some() {
        let replacement = register_replacement(&mut fields, &slots)?;
        if !take
            .world
            .compare_entity(take.position, &before, &replacement)
        {
            return None;
        }
    }
    Some(bytes)
}

pub(crate) fn extract_batch(
    world: World<'_>,
    pos: Pos,
    amount: i32,
    simulate: bool,
    accepts: Option<&dyn Fn(&Value) -> bool>,
) -> Option<Value> {
    if amount <= 0 {
        return None;
    }
    let (before, mut fields) = stock::ticker_snapshot(world, pos)?;
    let mut slots = register(&fields)?;
    let sample = slots
        .iter()
        .flatten()
        .find(|item| accepts.is_none_or(|f| f(item)))?
        .clone();
    let limit = amount.min(max_count(&sample)?).min(64);
    let mut extracted = 0;
    for slot in &mut slots {
        let Some(item) = slot.as_ref() else {
            continue;
        };
        if !same_item(&sample, item, true) {
            continue;
        }
        let n = (limit - extracted).min(count(item));
        let rest = count(item) - n;
        *slot = (rest > 0).then(|| with_count(item, rest));
        extracted += n;
        if extracted == limit {
            break;
        }
    }
    if extracted == 0 {
        return None;
    }
    let replacement = register_replacement(&mut fields, &slots)?;
    (simulate || world.compare_entity(pos, &before, &replacement))
        .then(|| with_count(&sample, extracted))
}

/// Release cash-register capacity is checked against empty slots before debit.
fn pay(
    inventory: &mut [Option<Value>],
    till: &mut [Option<Value>],
    costs: &[Entry],
    max: impl Fn(&Value) -> Option<i32>,
) -> Option<()> {
    let mut required = 0usize;
    for cost in costs {
        let cap = max(&cost.item_stack)?;
        if cost.count <= 0 || cap <= 0 {
            return None;
        }
        required = required.checked_add(((cost.count - 1) / cap + 1) as usize)?;
    }
    if required > till.iter().filter(|s| s.is_none()).count() {
        return None;
    }
    for cost in costs {
        let mut left = cost.count;
        for slot in inventory.iter_mut() {
            let Some(item) = slot.as_ref() else { continue };
            if !same_item(item, &cost.item_stack, true) {
                continue;
            }
            let n = left.min(count(item));
            if n <= 0 {
                continue;
            }
            if insert(till, &with_count(item, n), max(item)?) != n {
                return None;
            }
            let rest = count(item) - n;
            *slot = (rest > 0).then(|| with_count(item, rest));
            left -= n;
            if left == 0 {
                break;
            }
        }
        if left != 0 {
            return None;
        }
    }
    Some(())
}

fn collect(inventory: &mut [Option<Value>], till: &mut [Option<Value>]) -> Option<bool> {
    let mut moved = false;
    for slot in till {
        let Some(item) = slot.as_ref() else { continue };
        let n = insert(inventory, item, max_count(item)?);
        if n > 0 {
            moved = true;
            let rest = count(item) - n;
            *slot = (rest > 0).then(|| with_count(item, rest));
        }
    }
    Some(moved)
}

struct Inventory {
    original: Vec<Vec<u8>>,
    before: Slots,
    after: Slots,
}
impl Inventory {
    fn load(player: Entity<'_>) -> Option<Self> {
        let original: Vec<_> = (0..MAIN as u32)
            .map(|slot| player.player_inventory_stack(slot).unwrap_or_default())
            .collect();
        let before: Slots = original
            .iter()
            .map(|bytes| {
                if bytes.is_empty() {
                    Some(None)
                } else {
                    Some(Some(fastnbt::from_bytes(bytes).ok()?))
                }
            })
            .collect::<Option<_>>()?;
        Some(Self {
            original,
            after: before.clone(),
            before,
        })
    }

    fn changes(&self) -> Option<Vec<Change>> {
        self.before
            .iter()
            .zip(&self.after)
            .enumerate()
            .filter(|(_, (before, after))| before != after)
            .map(|(i, (_, after))| {
                Some(Change {
                    slot: i as u32,
                    before: self.original[i].clone(),
                    after: after
                        .as_ref()
                        .map(fastnbt::to_bytes)
                        .transpose()
                        .ok()?
                        .unwrap_or_default(),
                })
            })
            .collect()
    }
}

struct Change {
    slot: u32,
    before: Vec<u8>,
    after: Vec<u8>,
}

fn transaction(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    after: &[u8],
    changes: &[Change],
    reverse: bool,
) -> bool {
    let Some(tx) = TRANSACTIONS.get() else {
        return false;
    };
    let edits: Vec<_> = changes
        .iter()
        .map(|change| {
            let (expected, replacement) = if reverse {
                (&change.after, &change.before)
            } else {
                (&change.before, &change.after)
            };
            SlotEdit {
                slot: change.slot,
                expected,
                replacement,
            }
        })
        .collect();
    tx.compare(
        world,
        player,
        &edits,
        Some(BlockEntityEdit {
            position: pos,
            expected: before,
            replacement: after,
        }),
    )
}

/// Commit an installed/returned category filter with the same exact player
/// inventory preimages used by checkout. Full inventory leaves the category intact.
pub(crate) fn exchange_category(
    world: World<'_>,
    player: Entity<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    fields: &Compound,
    take: Option<(u32, &Value)>,
    give: Option<&Value>,
) -> bool {
    let Some(mut inventory) = Inventory::load(player) else {
        return false;
    };
    if let Some((slot, expected)) = take {
        let Some(entry) = inventory.after.get_mut(slot as usize) else {
            return false;
        };
        if entry.as_ref() != Some(expected) || count(expected) <= 0 {
            return false;
        }
        *entry = (count(expected) > 1).then(|| with_count(expected, count(expected) - 1));
    }
    if let Some(item) = give {
        let Some(max) = max_count(item) else {
            return false;
        };
        if insert(&mut inventory.after, item, max) != count(item) {
            return false;
        }
    }
    let (Ok(after), Some(changes)) = (fastnbt::to_bytes(fields), inventory.changes()) else {
        return false;
    };
    after.len() <= 60_000 && transaction(world, player, pos, before, &after, &changes, false)
}

enum Kind {
    Checkout { slot: u32, held: Value },
    Basket { slot: u32, held: Option<Value> },
    Collect,
}
struct Action {
    pos: Pos,
    incarnation: u64,
    frequency: Frequency,
    owner: Frequency,
    expires: u64,
    kind: Kind,
}
type Actions = HashMap<(usize, i32), Action>;
static ACTIONS: LazyLock<Mutex<Actions>> = LazyLock::new(Mutex::default);

/// The release consolidates shopping lists across the hotbar, including when
/// a different item is selected. Commit outside the staged block-use hand.
pub(crate) fn enqueue_basket(
    ctx: &UseBlock<'_>,
    before: &EntitySnapshot,
    frequency: Frequency,
    held: Option<Value>,
) -> Option<()> {
    let player = ctx.player?;
    let slot = player.player_selected_slot().filter(|s| *s < 9)?;
    queue(
        ctx.world,
        ctx.position,
        player,
        before,
        frequency,
        Kind::Basket { slot, held },
    )
}

/// Called only after the ticker's tuning and network access checks.
pub(crate) fn enqueue(
    ctx: &UseBlock<'_>,
    before: &EntitySnapshot,
    fields: &Compound,
    frequency: Frequency,
    held: Option<&Value>,
) -> Option<BlockUseResult> {
    let player = ctx.player?;
    let kind = if let Some(held) = held.filter(|item| item_id(item) == Some(logistics_shop::LIST)) {
        if !ctx.main_hand {
            return Some(BlockUseResult::Success);
        }
        Kind::Checkout {
            slot: player.player_selected_slot().filter(|s| *s < 9)?,
            held: held.clone(),
        }
    } else {
        if !register(fields)?.iter().any(Option::is_some) {
            return None;
        }
        Kind::Collect
    };
    queue(ctx.world, ctx.position, player, before, frequency, kind)?;
    Some(BlockUseResult::Success)
}

/// A keeper click buys a held shopping list, but never collects the register.
pub(crate) fn enqueue_keeper(
    world: World<'_>,
    pos: Pos,
    player: Entity<'_>,
    before: &EntitySnapshot,
    frequency: Frequency,
    held: Value,
) -> Option<()> {
    let kind = Kind::Checkout {
        slot: player.player_selected_slot().filter(|s| *s < 9)?,
        held,
    };
    queue(world, pos, player, before, frequency, kind)
}

fn queue(
    world: World<'_>,
    pos: Pos,
    player: Entity<'_>,
    before: &EntitySnapshot,
    frequency: Frequency,
    kind: Kind,
) -> Option<()> {
    let now = moddedmc_api::tick_count();
    let mut actions = ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    actions.retain(|_, a| a.expires > now);
    actions.entry((world.id(), player.id())).or_insert(Action {
        pos,
        incarnation: before.incarnation,
        frequency,
        owner: network::player_uuid(player)?,
        expires: now.saturating_add(40),
        kind,
    });
    Some(())
}

pub(crate) fn tick(world: World<'_>) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    let now = moddedmc_api::tick_count();
    let pending = {
        let mut actions = ACTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        actions.retain(|_, a| a.expires > now);
        let keys: Vec<_> = actions
            .keys()
            .filter(|(id, _)| *id == world.id())
            .copied()
            .collect();
        keys.into_iter()
            .filter_map(|key| actions.remove(&key).map(|a| (key.1, a)))
            .collect::<Vec<_>>()
    };
    for (id, action) in pending {
        entities.with_entity(world, id, |entity| {
            let Some(player) = entity.as_player() else {
                return;
            };
            if network::player_uuid(entity) != Some(action.owner) || !entity.may_build() {
                return;
            }
            let view = player.position();
            let delta = [
                view.x - f64::from(action.pos.x) - 0.5,
                view.y - f64::from(action.pos.y) - 0.5,
                view.z - f64::from(action.pos.z) - 0.5,
            ];
            if delta.iter().map(|n| n * n).sum::<f64>() > 64. {
                return;
            }
            player.action_bar(run(world, entity, action));
        });
    }
}

fn run_basket(
    world: World<'_>,
    player: Entity<'_>,
    action: &Action,
    slot: u32,
    held: Option<&Value>,
) -> &'static str {
    let Some((before, fields)) = crate::logistics_table::shop_snapshot(world, action.pos) else {
        return "Shop unavailable";
    };
    if before.incarnation != action.incarnation || player.player_selected_slot() != Some(slot) {
        return "Shop or selected hand changed";
    }
    let Some(mut inventory) = Inventory::load(player) else {
        return "Inventory unavailable";
    };
    let selected = slot as usize;
    if inventory.before[selected].as_ref() != held {
        return "Selected hand changed";
    }
    let is_list = |item: &Value| item_id(item) == Some(logistics_shop::LIST);
    let lists: Vec<_> = inventory.before[..9]
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            item.as_ref()
                .filter(|item| is_list(item))
                .map(|item| (index, item))
        })
        .collect();
    if lists.iter().any(|(_, item)| count(item) != 1) {
        return "Invalid shopping list stack";
    }
    let previous = held
        .filter(|item| is_list(item))
        .or_else(|| lists.last().map(|(_, item)| *item));
    if held.is_some() && previous.is_none() {
        return "Use an empty hand or Shopping List";
    }
    let replacement =
        match logistics_shop::add_to_basket(world, action.pos, &fields, action.frequency, previous)
        {
            Ok(item) => item,
            Err(message) => return message,
        };
    for (index, _) in lists {
        inventory.after[index] = None;
    }
    if inventory.after[selected].is_none() {
        inventory.after[selected] = Some(replacement);
    } else if insert(&mut inventory.after, &replacement, 1) != 1 {
        return "Shopping list does not fit";
    }
    let Some(mut changes) = inventory.changes() else {
        return "Inventory unavailable";
    };
    if changes.is_empty() {
        return "Shop stock limit reached";
    }
    // Guard the entire hotbar, including unchanged slots: a second list
    // inserted between reading and committing must not be silently ignored.
    for (index, original) in inventory.original.iter().take(9).enumerate() {
        if !changes.iter().any(|change| change.slot == index as u32) {
            changes.push(Change {
                slot: index as u32,
                before: original.clone(),
                after: original.clone(),
            });
        }
    }
    if transaction(
        world,
        player,
        action.pos,
        &before,
        &before.nbt,
        &changes,
        false,
    ) {
        "Added to shopping list"
    } else {
        "Shopping list changed; try again"
    }
}

fn run(world: World<'_>, player: Entity<'_>, action: Action) -> &'static str {
    if let Kind::Basket { slot, ref held } = action.kind {
        return run_basket(world, player, &action, slot, held.as_ref());
    }
    let Some((before, mut fields)) = stock::ticker_snapshot(world, action.pos) else {
        return "Stock ticker unavailable";
    };
    if before.incarnation != action.incarnation
        || stock::frequency(&fields) != Some(action.frequency)
        || !network::may_interact(world, action.frequency, player)
    {
        return "Stock ticker changed or locked";
    }
    let Some(mut till) = register(&fields) else {
        return "Cash register unavailable";
    };
    let Some(mut inventory) = Inventory::load(player) else {
        return "Inventory unavailable";
    };
    match action.kind {
        Kind::Basket { .. } => unreachable!("basket handled before ticker lookup"),
        Kind::Collect => {
            if collect(&mut inventory.after, &mut till) != Some(true) {
                return "No payment fits in inventory";
            }
            let Some((after, changes)) = replacement(&mut fields, &till, &inventory) else {
                return "Cash register unavailable";
            };
            if transaction(world, player, action.pos, &before, &after, &changes, false) {
                "Stock ticker payments collected"
            } else {
                "Payment collection changed; try again"
            }
        }
        Kind::Checkout { slot, held } => {
            if player.player_selected_slot() != Some(slot)
                || inventory.before[slot as usize].as_ref() != Some(&held)
                || stock::shop_ticker(world, action.pos) != Some(action.frequency)
            {
                return "Shopping list or keeper unavailable";
            }
            let Some((order, costs, address)) =
                logistics_shop::checkout_entries(world, action.frequency, &held)
            else {
                return "Shopping list is invalid or belongs to another network";
            };
            // The list itself is consumed with the payment, never a separate
            // hand write. The release only counts the 36 main inventory slots.
            inventory.after[slot as usize] = None;
            if pay(&mut inventory.after, &mut till, &costs, max_count).is_none() {
                return "Insufficient payment or cash register space";
            }
            let Some((after, changes)) = replacement(&mut fields, &till, &inventory) else {
                return "Cash register unavailable";
            };
            let paid = Cell::new(false);
            let success = stock::issue_authorized(
                world,
                action.frequency,
                &order,
                &address,
                || {
                    let committed =
                        transaction(world, player, action.pos, &before, &after, &changes, false);
                    paid.set(committed);
                    committed
                },
                || {
                    let expected = EntitySnapshot {
                        state: before.state,
                        incarnation: before.incarnation,
                        nbt: after.clone(),
                    };
                    if transaction(
                        world,
                        player,
                        action.pos,
                        &expected,
                        &before.nbt,
                        &changes,
                        true,
                    ) {
                        paid.set(false);
                    }
                },
            );
            if success {
                "Shopping list purchased"
            } else if paid.get() {
                "Payment recorded but dispatch failed; contact the keeper"
            } else {
                "Stock or payment changed; no purchase made"
            }
        }
    }
}

fn replacement(
    fields: &mut Compound,
    till: &[Option<Value>],
    inventory: &Inventory,
) -> Option<(Vec<u8>, Vec<Change>)> {
    save_register(fields, till)?;
    let bytes = fastnbt::to_bytes(fields).ok()?;
    (bytes.len() <= 60_000).then_some((bytes, inventory.changes()?))
}

pub(crate) fn drop_payments(world: World<'_>, pos: Pos, fields: &Compound) {
    let (Some(stacks), Some(till)) = (STACKS.get(), register(fields)) else {
        return;
    };
    let pos = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
    for item in till.into_iter().flatten() {
        if let Ok(bytes) = fastnbt::to_bytes(&item) {
            let _ = stacks.spawn(world, pos, [0., 0.125, 0.], &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn gold(n: i32) -> Value {
        fastnbt::nbt!({"id":"minecraft:gold_ingot","count":n})
    }
    #[test]
    fn exact_payment_across_slots_and_register_codec() {
        let named = fastnbt::nbt!({"id":"minecraft:gold_ingot","count":9i32,"components":{"minecraft:custom_data":{"named":1i32}}});
        let mut inventory = vec![Some(gold(1)), Some(named.clone()), Some(gold(3))];
        let mut till = vec![None; CAPACITY];
        let costs = vec![Entry {
            item_stack: gold(1),
            count: 3,
        }];
        assert!(pay(&mut inventory, &mut till, &costs, |_| Some(64)).is_some());
        assert_eq!(inventory, vec![None, Some(named), Some(gold(1))]);
        assert_eq!(till[0], Some(gold(3)));
        let mut fields = Compound::new();
        save_register(&mut fields, &till).unwrap();
        assert_eq!(register(&fields), Some(till));
    }
    #[test]
    fn full_register_and_insufficient_component_payment_are_rejected() {
        let mut inventory = vec![Some(gold(1))];
        let mut till = vec![Some(gold(1)); CAPACITY];
        let costs = vec![Entry {
            item_stack: gold(1),
            count: 2,
        }];
        assert!(pay(&mut inventory, &mut till, &costs, |_| Some(64)).is_none());
        assert_eq!(inventory, vec![Some(gold(1))]);
        let mut till = vec![None; CAPACITY];
        assert!(pay(&mut inventory, &mut till, &costs, |_| Some(64)).is_none());
        // All planning values are private copies, so failed simulation has no
        // live effects even when a partial simulated debit was possible.
    }
}
